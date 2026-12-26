// SPDX-License-Identifier: Apache-2.0
//! Pure `cadmpeg-asm` subphase-ordered incremental B-rep engine
//! (`AsmIncrementalEngine`), `O(1)` persistent `Arc`-paged snapshots/rewind
//! checkpoints, `AsmStepOutput`, and subphase-barriered multi-step wave execution.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::sync::Arc;

use cadmpeg_core::decode::{DecodeContext, DecodeTrace};
use cadmpeg_core::graph::follow;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, SourceAttribute};
use cadmpeg_ir::geometry::{pcurve::Pcurve, Curve, ProceduralCurve, ProceduralSurface, Surface};
use cadmpeg_ir::ids::{CurveId, EdgeId, FaceId, RegionId, SurfaceId};
use cadmpeg_ir::topology::edge_balance::EdgeBalance;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, Face, FaceBoundary, Loop, Point, Region, Shell,
    ShellMember, Unstated, Vertex,
};
use cadmpeg_ir::unknown::UnknownRecord;

use super::admission::{
    PassthroughTriggerMask, PassthroughUnknownTracker, SlotAdmissionError, SlotAdmissionTracker,
};
use super::graph::{ref_at, LiveSlotGraph, Subphase0Delta, R_PCURVE_ENCOUNTERED};
use super::minter::ScopeMinter;
use super::paged::{PagedArena, PagedMap, PagedSet};
use super::subphases::{
    build_source_attribute, clamp_single_edge_to_curve, compute_body_unit, compute_coedge_unit,
    compute_curve_unit, compute_edge_unit, compute_face_unit, compute_loop_unit,
    compute_pcurve_restate, compute_point_edge_carrier, compute_point_unit,
    compute_raw_pcurve_unit, compute_region_unit, compute_saved_edge_unit, compute_shell_unit,
    compute_surface_unit, compute_vertex_unit, is_edge_collapsed, BodyUnitResult, CoedgeUnitResult,
    CurveUnitResult, EdgeUnitResult, FaceUnitResult, LoopUnitResult, PointUnitResult,
    RawPcurveUnitResult, RegionUnitResult, SavedEdgeUnitResult, ShellUnitOutcome,
    SurfaceUnitResult, UnknownSurfaceFaceStat, VertexUnitResult,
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
use crate::brep::geometry::{coedge_pcurve_ref, collect_carrier};
use crate::brep::records::BodyNativeKey;
use crate::brep::{
    count_kind, decode_graph_with_workers, ApproximatedProceduralCurveEdge, AsmBrep, ChainOrder,
    FastMap, FastSet, LocalAsmBrep, Purpose, ScopedAsmBrep, Stats, UnboundedFace,
    UndecodedProceduralCurveEdge,
};
use crate::ids::{with_brep_namespace, BrepIdScope, IdFormat};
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
    chain_order_body_regions: PagedMap<i64, Arc<[RegionId]>>,
    chain_order_shell_faces: PagedMap<i64, Arc<[FaceId]>>,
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

    /// Materialize a dense [`AsmBrep`] strictly for test/shadow-oracle comparison.
    #[must_use]
    pub fn to_asm_brep_for_oracle(&self) -> AsmBrep {
        let mut chain_order = ChainOrder::default();
        for (body_slot, regions) in self.chain_order_body_regions.iter() {
            chain_order
                .body_regions
                .insert(body_slot, regions.iter().cloned().collect());
        }
        for (shell_slot, faces) in self.chain_order_shell_faces.iter() {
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
    point_units: PagedMap<i64, Arc<PointUnitResult>>,
    vertex_units: PagedMap<i64, Arc<VertexUnitResult>>,
    surface_units: PagedMap<i64, Arc<SurfaceUnitResult>>,
    raw_pcurve_units: PagedMap<i64, Arc<RawPcurveUnitResult>>,

    // Subphase 2 persistent unit outputs.
    curve_units: PagedMap<i64, Arc<CurveUnitResult>>,
    saved_edge_units: PagedMap<i64, Arc<SavedEdgeUnitResult>>,

    // Subphase 3 persistent unit outputs.
    edge_units: PagedMap<i64, Arc<EdgeUnitResult>>,
    coedge_units: PagedMap<i64, Arc<CoedgeUnitResult>>,
    loop_units: PagedMap<i64, Arc<LoopUnitResult>>,
    face_units: PagedMap<i64, Arc<FaceUnitResult>>,
    shell_units: PagedMap<i64, Arc<ShellUnitOutcome>>,
    region_units: PagedMap<i64, Arc<RegionUnitResult>>,
    body_units: PagedMap<i64, Arc<BodyUnitResult>>,
    body_native_key_slots: PagedMap<i64, Arc<BodyNativeKey>>,

    // Subphase 4a persistent restatement outputs.
    restated_coedge_slots: PagedMap<i64, PagedSet<i64>>, // pcurve_slot -> restated coedge slots
    pcurve_restate_traces: PagedMap<i64, DecodeTrace>,

    // Subphase 4b persistent attribute arbitration tables.
    /// Eligible host (`Face`/`Edge`) -> ordered attribute slots in its Pass-1 chain.
    host_attr_chains: PagedMap<i64, Arc<[i64]>>,
    /// `attr_slot` -> Pass-1 claimants `(host_slot, chain_ordinal)`.
    attr_claimants: PagedMap<i64, PagedSet<(i64, u32)>>,
    /// `attr_slot` -> currently emitted `(OrderKey, host_slot)`.
    attr_emitted: PagedMap<i64, (OrderKey, i64)>,

    // Subphase 4c persistent post-emit tables.
    collapsed_edges: PagedSet<i64>,
    point_edge_curves: PagedMap<i64, OrderKey>,
    shell_withheld_faces: PagedMap<i64, PagedSet<i64>>, // shell_slot -> withheld face slots
    withheld_records: PagedSet<i64>, // non-emitted candidate slots that are withheld

    // Inverse ownership maps for O(|body|) incremental BodyKind fold.
    body_emitted_regions: PagedMap<i64, PagedSet<i64>>,
    region_emitted_shells: PagedMap<i64, PagedSet<i64>>,
    shell_emitted_faces: PagedMap<i64, PagedSet<i64>>,
    face_emitted_loops: PagedMap<i64, PagedSet<i64>>,
    loop_emitted_coedges: PagedMap<i64, PagedSet<i64>>,

    // Output arenas + cumulative metadata.
    arenas: AsmPagedArenas,
    chain_order_body_regions: PagedMap<i64, Arc<[RegionId]>>,
    chain_order_shell_faces: PagedMap<i64, Arc<[FaceId]>>,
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
                point_units: PagedMap::new(),
                vertex_units: PagedMap::new(),
                surface_units: PagedMap::new(),
                raw_pcurve_units: PagedMap::new(),
                curve_units: PagedMap::new(),
                saved_edge_units: PagedMap::new(),
                edge_units: PagedMap::new(),
                coedge_units: PagedMap::new(),
                loop_units: PagedMap::new(),
                face_units: PagedMap::new(),
                shell_units: PagedMap::new(),
                region_units: PagedMap::new(),
                body_units: PagedMap::new(),
                body_native_key_slots: PagedMap::new(),
                restated_coedge_slots: PagedMap::new(),
                pcurve_restate_traces: PagedMap::new(),
                host_attr_chains: PagedMap::new(),
                attr_claimants: PagedMap::new(),
                attr_emitted: PagedMap::new(),
                collapsed_edges: PagedSet::new(),
                point_edge_curves: PagedMap::new(),
                shell_withheld_faces: PagedMap::new(),
                withheld_records: PagedSet::new(),
                body_emitted_regions: PagedMap::new(),
                region_emitted_shells: PagedMap::new(),
                shell_emitted_faces: PagedMap::new(),
                face_emitted_loops: PagedMap::new(),
                loop_emitted_coedges: PagedMap::new(),
                arenas: AsmPagedArenas::default(),
                chain_order_body_regions: PagedMap::new(),
                chain_order_shell_faces: PagedMap::new(),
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

    /// Materialize the current state as a dense [`AsmBrep`] for shadow-oracle comparison.
    #[must_use]
    pub fn to_asm_brep_for_oracle(&self) -> AsmBrep {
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
        out.to_asm_brep_for_oracle()
    }

    /// Apply one step (either incremental subphase closure or whole-table
    /// `Purpose::Unit` refill when triggered).
    ///
    /// On error (`Admission` or `Codec`), the engine state is rolled back cleanly
    /// to its pre-step checkpoint!
    pub fn apply_step(
        &mut self,
        ctx: &DecodeContext<'_>,
        input: &AsmStepInput<'_>,
        workers: usize,
    ) -> Result<AsmStepOutput, AsmStepError> {
        let rollback = self.checkpoint();
        let mut wave_tracker = WaveProvenanceTracker::default();
        match self.execute_single_step(ctx, input, workers, None, &mut wave_tracker) {
            Ok(out) => Ok(out),
            Err(err) => {
                self.rewind(&rollback);
                Err(err)
            }
        }
    }

    /// Execute a multi-step wave (`steps[0..M]`) with explicit [`InputSource`]
    /// dependency forwarding (`WaveBase`, `PriorStepInWave { step, subphase }`,
    /// `ThisStep(subphase)`) and per-step `O(1)` [`AsmRewindCheckpoint`]s.
    ///
    /// Subphase 0 runs sequentially across `0..M`; parallel subphases run across
    /// workers when `workers > 1 && shared.is_none()` and fold deterministically
    /// in strict step order (`s_0 -> ... -> s_{M-1}`), matching wave length `1`
    /// bit-for-bit!
    pub fn apply_wave(
        &mut self,
        ctx: &DecodeContext<'_>,
        steps: &[WaveStepInput<'_>],
        workers: usize,
    ) -> Result<WaveExecutionOutput, AsmStepError> {
        let wave_base_checkpoint = self.checkpoint();
        let mut results = Vec::with_capacity(steps.len());
        let mut wave_tracker = WaveProvenanceTracker::default();

        for (idx, step_input) in steps.iter().enumerate() {
            let step_u32 = u32::try_from(idx).unwrap_or(u32::MAX);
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

        Ok(WaveExecutionOutput {
            steps: results,
            wave_base_checkpoint,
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
        self.state.admission.admit_subtypes_on(ctx)?;

        // Check for duplicate slot indices inside `input.changes` (aliased slot).
        let mut seen_change_slots = FastSet::default();
        let mut aliased_slot = false;
        for ch in &input.changes {
            if !seen_change_slots.insert(ch.slot()) {
                aliased_slot = true;
            }
        }

        // Update static passthrough triggers for changed slots across ALL live slots.
        let mut dirty_unknown_slots = BTreeSet::<i64>::new();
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
        let resabs = input.header.and_then(|h| h.linear);

        // Subphase 0 (Sequential O(Δ)): Update LiveSlotGraph & reachability!
        let mut delta = self
            .state
            .graph
            .apply_subphase0(&input.changes, saved_entity_limit);

        // Determine execution plan (`Incremental` vs `DecodeWhole`).
        let whole_reason = if let Some(forced) = input.force_whole_decode {
            Some(forced)
        } else if !self.state.initialized {
            Some(WholeDecodeReason::InitialStep)
        } else if input.subtype_defs_mutated {
            Some(WholeDecodeReason::DeltaMutatesGlobalSubtypeDefs)
        } else if aliased_slot {
            Some(WholeDecodeReason::DeltaTouchesAliasedSlot)
        } else if delta.touched_shared_loop_or_coedge {
            Some(WholeDecodeReason::DeltaTouchesSharedLoopOrCoedge)
        } else {
            None
        };

        let plan = match whole_reason {
            Some(reason) => {
                // On `DecodeWhole`, mark all live slots dirty so our subphase DAG
                // rebuilds the persistent paged arenas cleanly in `Purpose::Unit`
                // semantics (with `double_sided = false` constantly!).
                self.expand_delta_to_whole(&mut delta, &mut dirty_unknown_slots);
                AsmStepPlan::DecodeWhole(reason)
            }
            None => AsmStepPlan::Incremental {
                dirty_slots: delta.changed_slots.clone(),
            },
        };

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

        let parallel_ok = workers > 1 && input.shared.is_none();

        // -------------------------------------------------------------------
        // Subphase 1 (Parallel): PointUnit, VertexUnit, SurfaceUnit, RawPcurveUnit
        // -------------------------------------------------------------------
        let dirty_points: Vec<i64> = delta.dirty_points.iter().copied().collect();
        let dirty_vertices: Vec<i64> = delta.dirty_vertices.iter().copied().collect();
        let dirty_surfaces: Vec<i64> = delta.dirty_surfaces.iter().copied().collect();
        let dirty_pcurves: Vec<i64> = delta.dirty_pcurves.iter().copied().collect();

        let (point_results, vertex_results, surface_results, pcurve_results) =
            if parallel_ok && (dirty_surfaces.len() + dirty_pcurves.len() >= 4) {
                let checkpoint = ctx.checkpoint();
                let graph = &self.state.graph;
                let token_table = input.token_table;
                let minter_ref = &minter;
                std::thread::scope(|scope| {
                    let h_pts = scope.spawn(|| {
                        dirty_points
                            .iter()
                            .map(|&s| Ok((s, compute_point_unit(graph, s, minter_ref)?)))
                            .collect::<Result<Vec<_>, CodecError>>()
                    });
                    let h_verts = scope.spawn(|| {
                        dirty_vertices
                            .iter()
                            .map(|&s| Ok((s, compute_vertex_unit(graph, s, minter_ref)?)))
                            .collect::<Result<Vec<_>, CodecError>>()
                    });
                    let h_surfs = scope.spawn(|| {
                        let local_arena = cadmpeg_core::decode::DecodeArena::new();
                        let local_ctx = checkpoint.resume(&local_arena);
                        dirty_surfaces
                            .iter()
                            .map(|&s| {
                                if graph.face_surface_counts.get(&s).copied().unwrap_or(0) > 0 {
                                    Ok((
                                        s,
                                        Some(compute_surface_unit(
                                            &local_ctx,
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
                            })
                            .collect::<Result<Vec<_>, CodecError>>()
                    });
                    let h_pcs = scope.spawn(|| {
                        let local_arena = cadmpeg_core::decode::DecodeArena::new();
                        let local_ctx = checkpoint.resume(&local_arena);
                        dirty_pcurves
                            .iter()
                            .map(|&s| {
                                if graph.has_reach(s, R_PCURVE_ENCOUNTERED) {
                                    Ok((
                                        s,
                                        Some(compute_raw_pcurve_unit(
                                            &local_ctx,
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
                            })
                            .collect::<Result<Vec<_>, CodecError>>()
                    });
                    let pts = h_pts.join().map_err(|_| {
                        CodecError::malformed("subphase 1 points worker panicked")
                    })??;
                    let verts = h_verts.join().map_err(|_| {
                        CodecError::malformed("subphase 1 vertices worker panicked")
                    })??;
                    let surfs = h_surfs.join().map_err(|_| {
                        CodecError::malformed("subphase 1 surfaces worker panicked")
                    })??;
                    let pcs = h_pcs.join().map_err(|_| {
                        CodecError::malformed("subphase 1 pcurves worker panicked")
                    })??;
                    Ok::<_, CodecError>((pts, verts, surfs, pcs))
                })?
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
                            .get(&s)
                            .copied()
                            .unwrap_or(0)
                            > 0
                        {
                            Ok((
                                s,
                                Some(compute_surface_unit(
                                    ctx,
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
                            Ok((
                                s,
                                Some(compute_raw_pcurve_unit(
                                    ctx,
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
            if let Some(old) = self.state.point_units.get(&slot).cloned() {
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
                self.state.point_units.remove(&slot);
            }
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase1LeavesAndRawCarriers, slot, step);
            }
        }

        for (slot, res) in vertex_results {
            if let Some(old) = self.state.vertex_units.get(&slot).cloned() {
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
                self.state.vertex_units.remove(&slot);
            }
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase1LeavesAndRawCarriers, slot, step);
            }
        }

        for (slot, res_opt) in surface_results {
            if let Some(old) = self.state.surface_units.remove(&slot) {
                self.state.unit_trace_totals.remove_trace(&old.trace);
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
            if let Some(faces) = self.state.graph.surface_faces.get(&slot) {
                for f in faces.iter() {
                    delta.dirty_faces.insert(f);
                }
            }
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase1LeavesAndRawCarriers, slot, step);
            }
        }

        let mut dirty_restate_pcurves = BTreeSet::<i64>::new();
        for (slot, res_opt) in pcurve_results {
            let old_decoded = self
                .state
                .raw_pcurve_units
                .get(&slot)
                .is_some_and(|u| u.pcurve_decoded);
            if let Some(old) = self.state.raw_pcurve_units.remove(&slot) {
                self.state.unit_trace_totals.remove_trace(&old.trace);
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
                if let Some(coedges) = self.state.graph.pcurve_coedges_rev.get(&slot) {
                    for ce in coedges.iter() {
                        delta.dirty_coedges.insert(ce);
                        if let Some(e) = self.state.graph.ref_at_slot(ce, 6) {
                            if let Some(cv) = self.state.graph.ref_at_slot(e, 8) {
                                delta.dirty_curves.insert(cv);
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

        // -------------------------------------------------------------------
        // Subphase 2 (Parallel, consumes Subphase 1): CurveUnit & SavedEdgeUnit
        // -------------------------------------------------------------------
        let dirty_curves: Vec<i64> = delta.dirty_curves.iter().copied().collect();
        let dirty_saved_edges: Vec<i64> = delta.dirty_saved_edges.iter().copied().collect();

        // Record wave provenance for Subphase 2 inputs from Subphase 1 (e.g. T21!).
        if let Some(step) = wave_step {
            for &cv in &dirty_curves {
                if let Some(edges) = self.state.graph.curve_edges_rev.get(&cv) {
                    for e in edges.iter() {
                        if let Some(uses) = self.state.graph.edge_face_uses.get(&e) {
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

        let (curve_results, saved_edge_results) = if parallel_ok && dirty_curves.len() >= 4 {
            let checkpoint = ctx.checkpoint();
            let graph = &self.state.graph;
            let surface_units = &self.state.surface_units;
            let pcurve_units = &self.state.raw_pcurve_units;
            let token_table = input.token_table;
            let minter_ref = &minter;
            std::thread::scope(|scope| {
                let h_curves = scope.spawn(|| {
                    let local_arena = cadmpeg_core::decode::DecodeArena::new();
                    let local_ctx = checkpoint.resume(&local_arena);
                    dirty_curves
                        .iter()
                        .map(|&cv| {
                            Ok((
                                cv,
                                compute_curve_unit(
                                    &local_ctx,
                                    graph,
                                    cv,
                                    (token_table, None, minter_ref),
                                    |si| {
                                        surface_units.get(&si).and_then(|u| u.raw_geometry.as_ref())
                                    },
                                    |pi| pcurve_units.get(&pi).and_then(|u| u.raw_nurbs.as_ref()),
                                )?,
                            ))
                        })
                        .collect::<Result<Vec<_>, CodecError>>()
                });
                let h_saved = scope.spawn(|| {
                    dirty_saved_edges
                        .iter()
                        .map(|&e| Ok((e, compute_saved_edge_unit(graph, e, minter_ref)?)))
                        .collect::<Result<Vec<_>, CodecError>>()
                });
                let cs = h_curves
                    .join()
                    .map_err(|_| CodecError::malformed("subphase 2 curves worker panicked"))??;
                let sv = h_saved.join().map_err(|_| {
                    CodecError::malformed("subphase 2 saved edges worker panicked")
                })??;
                Ok::<_, CodecError>((cs, sv))
            })?
        } else {
            let surface_units = &self.state.surface_units;
            let pcurve_units = &self.state.raw_pcurve_units;
            let cs = dirty_curves
                .iter()
                .map(|&cv| {
                    Ok((
                        cv,
                        compute_curve_unit(
                            ctx,
                            &self.state.graph,
                            cv,
                            (input.token_table, input.shared, &minter),
                            |si| surface_units.get(&si).and_then(|u| u.raw_geometry.as_ref()),
                            |pi| pcurve_units.get(&pi).and_then(|u| u.raw_nurbs.as_ref()),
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
            if let Some(old) = self.state.curve_units.remove(&cv_slot) {
                self.state.unit_trace_totals.remove_trace(&old.trace);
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
            if let Some(edges) = self.state.graph.curve_edges_rev.get(&cv_slot) {
                for e in edges.iter() {
                    delta.dirty_edges.insert(e);
                }
            }
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase2CurvesAndSavedEdges, cv_slot, step);
            }
        }

        for (edge_slot, res) in saved_edge_results {
            if let Some(old) = self.state.saved_edge_units.remove(&edge_slot) {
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
        // Subphase 3a (Parallel): Edge, Coedge, Loop, Face
        // -------------------------------------------------------------------
        let dirty_edges: Vec<i64> = delta.dirty_edges.iter().copied().collect();
        let dirty_coedges: Vec<i64> = delta.dirty_coedges.iter().copied().collect();
        let dirty_loops: Vec<i64> = delta.dirty_loops.iter().copied().collect();
        let dirty_faces: Vec<i64> = delta.dirty_faces.iter().copied().collect();

        let edge_results: Vec<(i64, EdgeUnitResult)> = dirty_edges
            .iter()
            .map(|&e| {
                let cv_unit = self
                    .state
                    .graph
                    .ref_at_slot(e, 8)
                    .and_then(|cv| self.state.curve_units.get(&cv).map(Arc::as_ref));
                Ok((
                    e,
                    compute_edge_unit(&self.state.graph, e, cv_unit, &minter)?,
                ))
            })
            .collect::<Result<Vec<_>, CodecError>>()?;

        let coedge_results: Vec<(i64, CoedgeUnitResult)> = dirty_coedges
            .iter()
            .map(|&ce| {
                let pc_unit = self
                    .state
                    .graph
                    .record(ce)
                    .and_then(coedge_pcurve_ref)
                    .and_then(|pc| self.state.raw_pcurve_units.get(&pc).map(Arc::as_ref));
                Ok((
                    ce,
                    compute_coedge_unit(
                        &self.state.graph,
                        ce,
                        pc_unit,
                        input.token_table,
                        save_format_major,
                        &minter,
                    )?,
                ))
            })
            .collect::<Result<Vec<_>, CodecError>>()?;

        let loop_results: Vec<(i64, LoopUnitResult)> = dirty_loops
            .iter()
            .map(|&lp| (lp, compute_loop_unit(&self.state.graph, lp, &minter)))
            .collect();

        let mut face_name_delta_bytes: i128 = 0;
        let face_results: Vec<(i64, FaceUnitResult)> = dirty_faces
            .iter()
            .map(|&f| {
                let su = self
                    .state
                    .graph
                    .ref_at_slot(f, 7)
                    .and_then(|s| self.state.surface_units.get(&s).map(Arc::as_ref));
                let local_arena = cadmpeg_core::decode::DecodeArena::new();
                let local_ctx = ctx.checkpoint().resume(&local_arena);
                Ok((
                    f,
                    compute_face_unit(&local_ctx, &self.state.graph, f, su, &minter)?,
                ))
            })
            .collect::<Result<Vec<_>, CodecError>>()?;

        let mut dirty_bodies_for_kind = BTreeSet::<i64>::new();
        let mut dirty_post_edges = BTreeSet::<i64>::new();

        // Fold Edges.
        for (e_slot, res) in edge_results {
            if let Some(old) = self.state.edge_units.remove(&e_slot) {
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
            if let Some(coedges) = self.state.graph.edge_coedges_rev.get(&e_slot) {
                for ce in coedges.iter() {
                    if let Some(cu) = self.state.coedge_units.get(&ce) {
                        if let Some(pc) = cu.pcurve_slot {
                            dirty_restate_pcurves.insert(pc);
                        }
                    }
                    if let Some(body) = self.body_of_coedge(ce) {
                        dirty_bodies_for_kind.insert(body);
                    }
                }
            }
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase3aTopology, e_slot, step);
            }
        }

        // Fold Coedges.
        for (ce_slot, res) in coedge_results {
            if let Some(old) = self.state.coedge_units.remove(&ce_slot) {
                if let Some(old_pc) = old.pcurve_slot {
                    dirty_restate_pcurves.insert(old_pc);
                }
                if let Some((k, _)) = &old.raw_coedge {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.coedges,
                        ArenaKind::Coedges,
                        *k,
                        &mut manifest,
                    );
                    if let Some(old_lp) = self.state.graph.ref_at_slot(ce_slot, 8) {
                        Self::remove_from_set_map(
                            &mut self.state.loop_emitted_coedges,
                            old_lp,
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
                if let Some(body) = self.body_of_coedge(ce_slot) {
                    dirty_bodies_for_kind.insert(body);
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
                if let Some(lp) = self.state.graph.ref_at_slot(ce_slot, 8) {
                    Self::insert_into_set_map(&mut self.state.loop_emitted_coedges, lp, ce_slot);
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
                self.state.coedge_units.insert(ce_slot, Arc::new(res));
                if let Some(body) = self.body_of_coedge(ce_slot) {
                    dirty_bodies_for_kind.insert(body);
                }
            }
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase3aTopology, ce_slot, step);
            }
        }

        // Fold Loops.
        for (lp_slot, res) in loop_results {
            if let Some(old) = self.state.loop_units.remove(&lp_slot) {
                if let Some((k, old_lp)) = &old.emitted {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.loops,
                        ArenaKind::Loops,
                        *k,
                        &mut manifest,
                    );
                    if let Some(old_face) = parse_entity_slot(old_lp.face.as_str()) {
                        Self::remove_from_set_map(
                            &mut self.state.face_emitted_loops,
                            old_face,
                            lp_slot,
                        );
                        if let Some(body) = self.body_of_face(old_face) {
                            dirty_bodies_for_kind.insert(body);
                        }
                    }
                }
            }
            if let Some((k, lp)) = &res.emitted {
                AsmPagedArenas::set(
                    &mut self.state.arenas.loops,
                    ArenaKind::Loops,
                    *k,
                    Arc::clone(lp),
                    &mut manifest,
                );
                if let Some(face_slot) = self.state.graph.ref_at_slot(lp_slot, 5) {
                    Self::insert_into_set_map(
                        &mut self.state.face_emitted_loops,
                        face_slot,
                        lp_slot,
                    );
                    if let Some(body) = self.body_of_face(face_slot) {
                        dirty_bodies_for_kind.insert(body);
                    }
                }
                self.state.loop_units.insert(lp_slot, Arc::new(res));
            }
            // Invalidate pcurves on coedges of this loop for Subphase 4a!
            if let Some(coedges) = self.state.graph.loop_coedges_rev.get(&lp_slot) {
                for ce in coedges.iter() {
                    if let Some(cu) = self.state.coedge_units.get(&ce) {
                        if let Some(pc) = cu.pcurve_slot {
                            dirty_restate_pcurves.insert(pc);
                        }
                    }
                }
            }
        }

        // Fold Faces.
        for (f_slot, res) in face_results {
            if let Some(old) = self.state.face_units.remove(&f_slot) {
                face_name_delta_bytes -= i128::from(old.name_retained_bytes);
                if let Some((k, old_face)) = &old.emitted {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.faces,
                        ArenaKind::Faces,
                        *k,
                        &mut manifest,
                    );
                    if let Some(old_shell) = parse_entity_slot(old_face.shell.as_str()) {
                        Self::remove_from_set_map(
                            &mut self.state.shell_emitted_faces,
                            old_shell,
                            f_slot,
                        );
                        if let Some(body) = self.body_of_shell(old_shell) {
                            dirty_bodies_for_kind.insert(body);
                        }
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
                if let Some(shell_slot) = parse_entity_slot(face.shell.as_str()) {
                    Self::insert_into_set_map(
                        &mut self.state.shell_emitted_faces,
                        shell_slot,
                        f_slot,
                    );
                    if let Some(body) = self.body_of_shell(shell_slot) {
                        dirty_bodies_for_kind.insert(body);
                    }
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
            if res.emitted.is_some() {
                self.state.face_units.insert(f_slot, Arc::new(res));
            }
            // Invalidate pcurves on this face for Subphase 4a (`Loop -> Face -> Surface` dep!).
            if let Some(walk) = self.state.graph.face_walks.get(&f_slot) {
                for &(pc, _) in walk.pcurve_uses.iter() {
                    dirty_restate_pcurves.insert(pc);
                }
            }
            if let Some(step) = wave_step {
                wave_tracker.record(SubphaseId::Subphase3aTopology, f_slot, step);
            }
        }
        if face_name_delta_bytes > 0 {
            self.state
                .unit_trace_totals
                .add_retained_bytes(u64::try_from(face_name_delta_bytes).unwrap_or(u64::MAX));
        } else if face_name_delta_bytes < 0 {
            self.state
                .unit_trace_totals
                .remove_retained_bytes(u64::try_from(-face_name_delta_bytes).unwrap_or(u64::MAX));
        }

        // -------------------------------------------------------------------
        // Subphase 3b: Shells -> Regions -> Bodies + Seq `body_native_keys` fold
        // -------------------------------------------------------------------
        let dirty_shells: Vec<i64> = delta.dirty_shells.iter().copied().collect();
        let mut dirty_regions = delta.dirty_regions.clone();
        let mut dirty_bodies = delta.dirty_bodies.clone();

        for shell_slot in dirty_shells {
            let old = self.state.shell_units.remove(&shell_slot);
            if let Some(old_outcome) = old {
                if let ShellUnitOutcome::Emitted {
                    order_key, shell, ..
                } = &*old_outcome
                {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.shells,
                        ArenaKind::Shells,
                        *order_key,
                        &mut manifest,
                    );
                    self.state.chain_order_shell_faces.remove(&shell_slot);
                    if let Some(old_reg) = parse_entity_slot(shell.region.as_str()) {
                        Self::remove_from_set_map(
                            &mut self.state.region_emitted_shells,
                            old_reg,
                            shell_slot,
                        );
                        dirty_regions.insert(old_reg);
                        if let Some(body) = self.body_of_region(old_reg) {
                            dirty_bodies_for_kind.insert(body);
                        }
                    }
                }
            }

            let outcome = compute_shell_unit(&self.state.graph, shell_slot, &minter);
            match &outcome {
                ShellUnitOutcome::Emitted {
                    order_key,
                    shell,
                    chain_order_faces,
                } => {
                    // Clear any prior `Pass::Shells` unknown if shell transitioned back to Emitted!
                    let (old_k, _) = self.state.unknowns.sync_shell_unknown(
                        ctx,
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
                        .get(&shell_slot)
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
                    if let Some(reg) = parse_entity_slot(shell.region.as_str()) {
                        Self::insert_into_set_map(
                            &mut self.state.region_emitted_shells,
                            reg,
                            shell_slot,
                        );
                        dirty_regions.insert(reg);
                        if let Some(body) = self.body_of_region(reg) {
                            dirty_bodies_for_kind.insert(body);
                        }
                    }
                    self.state.shell_units.insert(shell_slot, Arc::new(outcome));
                }
                ShellUnitOutcome::RetainedUnknown => {
                    // Emitted-shell -> `Pass::Shells` retained-unknown transition!
                    let rec = self.state.graph.record(shell_slot);
                    let local_arena = cadmpeg_core::decode::DecodeArena::new();
                    let local_ctx = ctx.checkpoint().resume(&local_arena);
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
                    let (old_k, _) = self.state.unknowns.sync_shell_unknown(
                        ctx,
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
        }

        for reg_slot in dirty_regions {
            if let Some(old) = self.state.region_units.remove(&reg_slot) {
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
            let res = compute_region_unit(
                &self.state.graph,
                reg_slot,
                |s| {
                    matches!(
                        self.state.shell_units.get(&s).map(Arc::as_ref),
                        Some(ShellUnitOutcome::Emitted { .. })
                    )
                },
                &minter,
            );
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
        }

        let mut body_name_delta_bytes: i128 = 0;
        let mut keyed_bodies_changed = false;
        for body_slot in dirty_bodies {
            if let Some(old) = self.state.body_units.remove(&body_slot) {
                body_name_delta_bytes -= i128::from(old.name_retained_bytes);
                if let Some((k, _)) = &old.emitted {
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.bodies,
                        ArenaKind::Bodies,
                        *k,
                        &mut manifest,
                    );
                    self.state.chain_order_body_regions.remove(&body_slot);
                }
                if old.native_key.is_some() {
                    self.state.body_native_key_slots.remove(&body_slot);
                    AsmPagedArenas::remove(
                        &mut self.state.arenas.body_native_keys,
                        ArenaKind::BodyNativeKeys,
                        OrderKey::new(OrderPass::Containers, body_slot, 0),
                        &mut manifest,
                    );
                    keyed_bodies_changed = true;
                }
            }
            let local_arena = cadmpeg_core::decode::DecodeArena::new();
            let local_ctx = ctx.checkpoint().resume(&local_arena);
            let res = compute_body_unit(
                &local_ctx,
                &self.state.graph,
                body_slot,
                input.stream,
                &minter,
            )?;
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
            self.state
                .unit_trace_totals
                .add_retained_bytes(u64::try_from(body_name_delta_bytes).unwrap_or(u64::MAX));
        } else if body_name_delta_bytes < 0 {
            self.state
                .unit_trace_totals
                .remove_retained_bytes(u64::try_from(-body_name_delta_bytes).unwrap_or(u64::MAX));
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
            if let Some(verts) = self.state.graph.point_vertices_rev.get(&pt) {
                for v in verts.iter() {
                    if let Some(edges) = self.state.graph.vertex_edges_rev.get(&v) {
                        for e in edges.iter() {
                            dirty_post_edges.insert(e);
                            if let Some(coedges) = self.state.graph.edge_coedges_rev.get(&e) {
                                for ce in coedges.iter() {
                                    if let Some(cu) = self.state.coedge_units.get(&ce) {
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
            if let Some(edges) = self.state.graph.vertex_edges_rev.get(&v) {
                for e in edges.iter() {
                    dirty_post_edges.insert(e);
                    if let Some(coedges) = self.state.graph.edge_coedges_rev.get(&e) {
                        for ce in coedges.iter() {
                            if let Some(cu) = self.state.coedge_units.get(&ce) {
                                if let Some(pc) = cu.pcurve_slot {
                                    dirty_restate_pcurves.insert(pc);
                                }
                            }
                        }
                    }
                }
            }
        }

        for pc_slot in dirty_restate_pcurves {
            // First revert any previously restated coedges of this pcurve back to raw.
            if let Some(prev_ce_set) = self.state.restated_coedge_slots.remove(&pc_slot) {
                for ce_slot in prev_ce_set.iter() {
                    if let Some(cu) = self.state.coedge_units.get(&ce_slot) {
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
            if let Some(old_trace) = self.state.pcurve_restate_traces.remove(&pc_slot) {
                self.state.unit_trace_totals.remove_trace(&old_trace);
            }

            let Some(raw_pc_unit) = self.state.raw_pcurve_units.get(&pc_slot).cloned() else {
                continue;
            };
            let Some((pc_order_key, raw_pcurve)) = &raw_pc_unit.raw_pcurve else {
                continue;
            };
            let mut ref_coedges: Vec<(i64, Arc<CoedgeUnitResult>)> = Vec::new();
            if let Some(ce_set) = self.state.graph.pcurve_coedges_rev.get(&pc_slot) {
                for ce_slot in ce_set.iter() {
                    if let Some(cu) = self.state.coedge_units.get(&ce_slot) {
                        if cu.raw_coedge.is_some() {
                            ref_coedges.push((ce_slot, Arc::clone(cu)));
                        }
                    }
                }
            }
            let ref_slice: Vec<(i64, &CoedgeUnitResult)> = ref_coedges
                .iter()
                .map(|(s, arc)| (*s, arc.as_ref()))
                .collect();

            let restate = compute_pcurve_restate(
                ctx,
                pc_slot,
                raw_pcurve,
                &ref_slice,
                resabs,
                |id| {
                    parse_entity_slot(id.as_str())
                        .and_then(|s| self.state.loop_units.get(&s))
                        .and_then(|u| u.emitted.as_ref().map(|(_, v)| v.as_ref()))
                },
                |id| {
                    parse_entity_slot(id.as_str())
                        .and_then(|s| self.state.face_units.get(&s))
                        .and_then(|u| u.emitted.as_ref().map(|(_, v)| v.as_ref()))
                },
                |id| {
                    parse_entity_slot(id.as_str())
                        .and_then(|s| self.state.surface_units.get(&s))
                        .and_then(|u| u.primary_surface.as_deref())
                },
                |id| {
                    parse_entity_slot(id.as_str())
                        .and_then(|s| self.state.edge_units.get(&s))
                        .and_then(|u| u.raw_edge.as_ref().map(|(_, v)| v.as_ref()))
                },
                |id| {
                    parse_entity_slot(id.as_str())
                        .and_then(|s| self.state.vertex_units.get(&s))
                        .and_then(|u| u.emitted.as_ref().map(|(_, v)| v.as_ref()))
                },
                |id| {
                    parse_entity_slot(id.as_str())
                        .and_then(|s| self.state.point_units.get(&s))
                        .and_then(|u| u.emitted.as_ref().map(|(_, v)| v.as_ref()))
                },
            )?;

            self.state.unit_trace_totals.add_trace(&restate.trace);
            self.state
                .pcurve_restate_traces
                .insert(pc_slot, restate.trace);

            AsmPagedArenas::set(
                &mut self.state.arenas.pcurves,
                ArenaKind::Pcurves,
                *pc_order_key,
                restate.restated_pcurve,
                &mut manifest,
            );
            let mut new_restated = PagedSet::new();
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
        // Subphase 4b: Attribute first-claim arbitration (Pass 1 + Pass 2)
        // -------------------------------------------------------------------
        self.run_subphase4b_attributes(&delta, &minter, &mut manifest)?;

        // -------------------------------------------------------------------
        // Subphase 4c: Complete edge predicates, BodyKind fold, edge clamping,
        //              PassthroughUnknownTracker, withheld `bytes_in` + `shell.unstated`
        // -------------------------------------------------------------------
        // 1. Collapsed edges + synthetic point-edge carriers + NURBS domain clamping.
        for e_slot in dirty_post_edges {
            let was_collapsed = self.state.collapsed_edges.contains(&e_slot);
            let now_collapsed = is_edge_collapsed(&self.state.graph, e_slot);
            if was_collapsed != now_collapsed {
                if now_collapsed {
                    self.state.collapsed_edges.insert(e_slot);
                } else {
                    self.state.collapsed_edges.remove(&e_slot);
                }
                if let Some(coedges) = self.state.graph.edge_coedges_rev.get(&e_slot) {
                    for ce in coedges.iter() {
                        if let Some(body) = self.body_of_coedge(ce) {
                            dirty_bodies_for_kind.insert(body);
                        }
                    }
                }
            }

            // Remove any prior synthetic point-edge curve for `e_slot`.
            if let Some(old_pe_key) = self.state.point_edge_curves.remove(&e_slot) {
                AsmPagedArenas::remove(
                    &mut self.state.arenas.curves,
                    ArenaKind::Curves,
                    old_pe_key,
                    &mut manifest,
                );
            }

            let Some(edge_unit) = self.state.edge_units.get(&e_slot).cloned() else {
                continue;
            };
            let Some((e_key, raw_edge)) = &edge_unit.raw_edge else {
                continue;
            };
            let mut final_edge = (**raw_edge).clone();

            // Synthetic point-edge carrier predicate (`geometry.rs:1066-1138`).
            if let Some((curve_id, curve)) = compute_point_edge_carrier(
                &self.state.graph,
                e_slot,
                &final_edge,
                |v_id| {
                    let v_slot = parse_entity_slot(v_id.as_str())?;
                    let v_unit = self.state.vertex_units.get(&v_slot)?;
                    let (_, vertex) = v_unit.emitted.as_ref()?;
                    let p_slot = parse_entity_slot(vertex.point.as_str())?;
                    let p_unit = self.state.point_units.get(&p_slot)?;
                    let (_, pt) = p_unit.emitted.as_ref()?;
                    Some(pt.position())
                },
                &minter,
            ) {
                let pe_key = OrderKey::new(OrderPass::PointEdges, e_slot, 0);
                AsmPagedArenas::set(
                    &mut self.state.arenas.curves,
                    ArenaKind::Curves,
                    pe_key,
                    Arc::new(curve),
                    &mut manifest,
                );
                self.state.point_edge_curves.insert(e_slot, pe_key);
                final_edge.carrier = EdgeCarrier::Curve(curve_id);
            }

            // Edge parameter range domain clamping (`geometry.rs:963-999`).
            if let Some(curve_id) = final_edge.curve() {
                let curve_arc = self.find_emitted_curve(curve_id);
                if let Some(clamped) =
                    clamp_single_edge_to_curve(&final_edge, curve_arc.as_deref())?
                {
                    final_edge = clamped;
                }
            }

            AsmPagedArenas::set(
                &mut self.state.arenas.edges,
                ArenaKind::Edges,
                *e_key,
                Arc::new(final_edge),
                &mut manifest,
            );
        }

        // 2. Sequential `BodyKind` fold (`double_sided = false` constantly for `Purpose::Unit`).
        for body_slot in dirty_bodies_for_kind {
            if let Some(body_unit) = self.state.body_units.get(&body_slot).cloned() {
                if let Some((b_key, base_body)) = &body_unit.emitted {
                    let kind = self.compute_body_kind_unit(body_slot);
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
        for slot in dirty_unknown_slots {
            let rec = self.state.graph.record(slot);
            let local_arena = cadmpeg_core::decode::DecodeArena::new();
            let local_ctx = ctx.checkpoint().resume(&local_arena);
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

        // 4. Withheld `bytes_in` validation (even when `keep == false`) & `shell.unstated`!
        self.validate_withheld_and_shell_unstated(&delta, input.bytes, &minter, &mut manifest)?;

        // 5. Recompute exact cumulative `Stats` across units.
        self.recompute_stats();

        // 6. Replay cumulative additive resource totals on `ctx` to enforce
        //    exact resource-limit refusal parity (e.g., `T5` retained-byte limit).
        let total_trace = self.state.total_trace_totals();
        if !total_trace.apply_to(ctx) {
            // Re-run exact checks against `ctx` to surface the precise `CodecError::ResourceLimit`.
            self.state.admission.admit_subtypes_on(ctx)?;
            if let Some(([_, retained, _], _)) = total_trace.summary() {
                if retained > 0 {
                    ctx.retain_bytes(retained, "retain ASM incremental state")?;
                }
            }
            return Err(AsmStepError::Codec(CodecError::malformed(
                "ASM incremental resource trace refused by decode context",
            )));
        }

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

    fn expand_delta_to_whole(
        &self,
        delta: &mut Subphase0Delta,
        dirty_unknown_slots: &mut BTreeSet<i64>,
    ) {
        for (slot, _) in self.state.graph.records.iter() {
            dirty_unknown_slots.insert(slot);
            match self.state.graph.kind(slot) {
                Some(RecordKind::Point) => {
                    delta.dirty_points.insert(slot);
                }
                Some(RecordKind::Vertex | RecordKind::TVertex) => {
                    delta.dirty_vertices.insert(slot);
                }
                Some(RecordKind::Edge | RecordKind::TEdge) => {
                    delta.dirty_edges.insert(slot);
                    if self.state.graph.saved_free_edges.contains(&slot) {
                        delta.dirty_saved_edges.insert(slot);
                    }
                }
                Some(RecordKind::Coedge | RecordKind::TCoedge) => {
                    delta.dirty_coedges.insert(slot);
                }
                Some(RecordKind::Loop) => {
                    delta.dirty_loops.insert(slot);
                }
                Some(RecordKind::Face) => {
                    delta.dirty_faces.insert(slot);
                    if let Some(s) = self.state.graph.ref_at_slot(slot, 7) {
                        delta.dirty_surfaces.insert(s);
                    }
                }
                Some(RecordKind::Pcurve) => {
                    delta.dirty_pcurves.insert(slot);
                }
                Some(
                    RecordKind::Straight
                    | RecordKind::Ellipse
                    | RecordKind::DegenerateCurve
                    | RecordKind::Intcurve,
                ) => {
                    delta.dirty_curves.insert(slot);
                }
                Some(RecordKind::Shell) => {
                    delta.dirty_shells.insert(slot);
                }
                Some(RecordKind::RegionOrLump) => {
                    delta.dirty_regions.insert(slot);
                }
                Some(RecordKind::Body) => {
                    delta.dirty_bodies.insert(slot);
                }
                _ => {}
            }
            if (self.state.graph.flag(slot) & FLAG_ENDS_WITH_ATTRIB) != 0 {
                delta.dirty_attribs.insert(slot);
            }
        }
    }

    fn run_subphase4b_attributes(
        &mut self,
        delta: &Subphase0Delta,
        minter: &ScopeMinter,
        manifest: &mut DirtyEditManifest,
    ) -> Result<(), CodecError> {
        // Identify dirty eligible hosts (`Face` with `R_FACE`, `Edge|TEdge` with `R_EDGE`)
        // and dirty attributes.
        let mut dirty_hosts = BTreeSet::<i64>::new();
        for &f in &delta.dirty_faces {
            dirty_hosts.insert(f);
        }
        for &e in &delta.dirty_edges {
            dirty_hosts.insert(e);
        }
        let mut dirty_attrs = BTreeSet::<i64>::new();
        for &a in &delta.dirty_attribs {
            if self.state.graph.kind(a).is_some_and(|k| {
                matches!(k, RecordKind::Face | RecordKind::Edge | RecordKind::TEdge)
            }) || self.state.host_attr_chains.contains_key(&a)
            {
                dirty_hosts.insert(a);
            } else {
                dirty_attrs.insert(a);
            }
        }
        // Also find any hosts whose existing chain contains a dirty attribute!
        let seed_attrs: Vec<i64> = dirty_attrs.iter().copied().collect();
        for attr in seed_attrs {
            if let Some(claimants) = self.state.attr_claimants.get(&attr) {
                for (host, _) in claimants.iter() {
                    dirty_hosts.insert(host);
                }
            }
        }

        // Update Pass-1 chains for dirty hosts and collect all affected attributes.
        for host_slot in dirty_hosts {
            if let Some(old_chain) = self.state.host_attr_chains.remove(&host_slot) {
                for (ord, &attr_slot) in old_chain.iter().enumerate() {
                    let ord_u32 = u32::try_from(ord).unwrap_or(u32::MAX);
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
                        let ord_u32 = u32::try_from(ord).unwrap_or(u32::MAX);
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
            if let Some(children) = self.state.graph.attr_owner_rev.get(&cur) {
                for ch in children.iter() {
                    dirty_attrs.insert(ch);
                    stack.push(ch);
                }
            }
        }

        // Arbitrate each dirty attribute: Pass 1 first-claim (minimum host_slot) wins;
        // otherwise Pass 2 `attribute_owner` chain up to an eligible host!
        for attr_slot in dirty_attrs {
            if let Some((old_key, _)) = self.state.attr_emitted.remove(&attr_slot) {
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
                .get(&attr_slot)
                .and_then(PagedSet::first)
            {
                if let Some(target) = self.attr_target_of_host(winner_host, minter) {
                    let key = OrderKey::new(OrderPass::Attributes, winner_host, chain_ord);
                    let attr = Arc::new(build_source_attribute(rec, target, minter)?);
                    AsmPagedArenas::set(
                        &mut self.state.arenas.attributes,
                        ArenaKind::Attributes,
                        key,
                        attr,
                        manifest,
                    );
                    self.state
                        .attr_emitted
                        .insert(attr_slot, (key, winner_host));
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
                    let attr = Arc::new(build_source_attribute(rec, target, minter)?);
                    AsmPagedArenas::set(
                        &mut self.state.arenas.attributes,
                        ArenaKind::Attributes,
                        key,
                        attr,
                        manifest,
                    );
                    self.state.attr_emitted.insert(attr_slot, (key, host_slot));
                }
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

    fn find_emitted_curve(&self, curve_id: &CurveId) -> Option<Arc<Curve>> {
        let s = curve_id.as_str();
        // Fast path: standard entity#<slot> or entity#<slot>:reversed or point-edge-curve#<slot>
        if let Some(slot) = parse_entity_slot(s) {
            if let Some(cu) = self.state.curve_units.get(&slot) {
                for (_, c) in &cu.curves {
                    if &c.id == curve_id {
                        return Some(Arc::clone(c));
                    }
                }
            }
        }
        None
    }

    /// Compute `BodyKind` for `body_slot` matching `Boundaries::kinds(|_| false, |e| collapsed.contains(e))`
    /// (`double_sided = false` constantly for `Purpose::Unit`).
    fn compute_body_kind_unit(&self, body_slot: i64) -> BodyKind {
        let mut has_faces = false;
        let mut has_wires = false;
        let mut open_faces = false;
        let mut uses: EdgeBalance<EdgeId> = EdgeBalance::default();

        let Some(regions) = self.state.body_emitted_regions.get(&body_slot) else {
            return BodyKind::Wire;
        };
        for reg_slot in regions.iter() {
            let Some(shells) = self.state.region_emitted_shells.get(&reg_slot) else {
                continue;
            };
            for shell_slot in shells.iter() {
                let shell_key = OrderKey::new(OrderPass::Shells, shell_slot, 0);
                if let Some(shell) = self.state.arenas.shells.get(shell_key) {
                    let is_wire_member = |m: &ShellMember| {
                        matches!(
                            m,
                            ShellMember::WireEdge { .. } | ShellMember::FreeVertex { .. }
                        )
                    };
                    has_wires |= shell.members.iter().any(is_wire_member);
                }
                let Some(faces) = self.state.shell_emitted_faces.get(&shell_slot) else {
                    continue;
                };
                for face_slot in faces.iter() {
                    let face_key = OrderKey::new(OrderPass::FaceRows, face_slot, 0);
                    let Some(face) = self.state.arenas.faces.get(face_key) else {
                        continue;
                    };
                    has_faces = true;
                    let whole = face.loops.boundary().is_some_and(FaceBoundary::is_empty);
                    // `double_sided` is ALWAYS `false` in `Purpose::Unit`!
                    open_faces |= !whole;

                    if let Some(loops) = self.state.face_emitted_loops.get(&face_slot) {
                        for lp_slot in loops.iter() {
                            if let Some(coedges) = self.state.loop_emitted_coedges.get(&lp_slot) {
                                for ce_slot in coedges.iter() {
                                    let ce_key = OrderKey::new(OrderPass::Coedges, ce_slot, 0);
                                    if let Some(coedge) = self.state.arenas.coedges.get(ce_key) {
                                        let collapsed = parse_entity_slot(coedge.edge.as_str())
                                            .is_some_and(|e| {
                                                self.state.collapsed_edges.contains(&e)
                                            });
                                        if !collapsed {
                                            uses.add(coedge.edge.clone(), coedge.sense);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        match (has_faces, has_wires) {
            (false, _) => BodyKind::Wire,
            (true, true) => BodyKind::General,
            (true, false) if uses.closes().unwrap_or(!open_faces) => BodyKind::Solid,
            (true, false) => BodyKind::Sheet,
        }
    }

    /// Exact `list_withheld_dense` parity when `keep == false`:
    /// 1. Validates `r.bytes_in(bytes)?` on every withheld record,
    /// 2. Sets `shell.unstated = Some(Unstated::Members)` on the owning shell
    ///    of any withheld face (and clears it if the withheld face disappears!).
    fn validate_withheld_and_shell_unstated(
        &mut self,
        delta: &Subphase0Delta,
        bytes: &[u8],
        minter: &ScopeMinter,
        manifest: &mut DirtyEditManifest,
    ) -> Result<(), CodecError> {
        let mut candidate_slots = BTreeSet::<i64>::new();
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
        // Also re-validate any existing withheld records against `bytes`.
        for s in self.state.withheld_records.iter() {
            candidate_slots.insert(s);
        }

        let mut shells_to_refresh = BTreeSet::<i64>::new();
        for slot in candidate_slots {
            // Unlink prior withheld face ownership if present.
            let was_withheld = self.state.withheld_records.contains(&slot);
            if was_withheld {
                let mut remove_from = Vec::new();
                for (sh, set) in self.state.shell_withheld_faces.iter() {
                    if set.contains(&slot) {
                        remove_from.push(sh);
                    }
                }
                for sh in remove_from {
                    Self::remove_from_set_map(&mut self.state.shell_withheld_faces, sh, slot);
                    shells_to_refresh.insert(sh);
                }
            }

            if self.is_entity_emitted(slot) {
                self.state.withheld_records.remove(&slot);
                continue;
            }
            let Some(rec) = self.state.graph.record(slot) else {
                self.state.withheld_records.remove(&slot);
                continue;
            };
            let Some(kind) = self.state.graph.kind(slot) else {
                self.state.withheld_records.remove(&slot);
                continue;
            };
            let is_withheld = self.is_slot_withheld(slot, kind, rec);
            if !is_withheld {
                self.state.withheld_records.remove(&slot);
                continue;
            }
            self.state.withheld_records.insert(slot);

            // Validate `bytes_in(bytes)?` EVEN WHEN `keep == false` (`given_up.rs:175`, `T5`)!
            let _ = rec.bytes_in(bytes)?;

            if kind == RecordKind::Face {
                if let Some(owner) = self.state.graph.ref_at_slot(slot, 5) {
                    let shell_slot = self
                        .state
                        .graph
                        .subshell_ancestor_shells
                        .get(&owner)
                        .copied()
                        .unwrap_or(owner);
                    Self::insert_into_set_map(
                        &mut self.state.shell_withheld_faces,
                        shell_slot,
                        slot,
                    );
                    shells_to_refresh.insert(shell_slot);
                }
                // Validate `unknown_record_id` on un-emitted face children identically to baseline.
                let _ = minter.unknown_record_id(rec)?;
            }
        }

        // Refresh `shell.unstated` on affected emitted shells.
        for shell_slot in shells_to_refresh {
            if let Some(ShellUnitOutcome::Emitted {
                order_key, shell, ..
            }) = self.state.shell_units.get(&shell_slot).map(Arc::as_ref)
            {
                let mut updated = (**shell).clone();
                if self
                    .state
                    .shell_withheld_faces
                    .get(&shell_slot)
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
                .get(&slot)
                .is_some_and(|u| u.emitted.is_some()),
            Some(RecordKind::Loop) => self
                .state
                .loop_units
                .get(&slot)
                .is_some_and(|u| u.emitted.is_some()),
            Some(RecordKind::Coedge | RecordKind::TCoedge) => self
                .state
                .coedge_units
                .get(&slot)
                .is_some_and(|u| u.raw_coedge.is_some()),
            Some(RecordKind::Edge | RecordKind::TEdge) => self
                .state
                .edge_units
                .get(&slot)
                .is_some_and(|u| u.raw_edge.is_some()),
            Some(RecordKind::Vertex | RecordKind::TVertex) => self
                .state
                .vertex_units
                .get(&slot)
                .is_some_and(|u| u.emitted.is_some()),
            Some(RecordKind::Point) => self
                .state
                .point_units
                .get(&slot)
                .is_some_and(|u| u.emitted.is_some()),
            Some(RecordKind::RegionOrLump) => self
                .state
                .region_units
                .get(&slot)
                .is_some_and(|u| u.emitted.is_some()),
            Some(RecordKind::Body) => self
                .state
                .body_units
                .get(&slot)
                .is_some_and(|u| u.emitted.is_some()),
            Some(RecordKind::Shell) => matches!(
                self.state.shell_units.get(&slot).map(Arc::as_ref),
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

    fn recompute_stats(&mut self) {
        let mut stats = Stats::default();
        // Face-level stats (missing face surface kinds + dangling pcurves).
        for (_, walk) in self.state.graph.face_walks.iter() {
            if let Some(missing) = walk.missing_surface_kind {
                count_kind(&mut stats.missing_face_surface_kinds, missing);
            }
            for _ in 0..walk.dangling_pcurve_count {
                count_kind(&mut stats.undecoded_pcurve_kinds, "dangling-reference");
            }
        }
        // Surface-unit stats (including per-face unknown surface stats).
        for (surf_slot, su) in self.state.surface_units.iter() {
            stats.merge(&su.stats);
            if let Some(face_stat) = &su.unknown_face_stat {
                let face_count = self
                    .state
                    .graph
                    .face_surface_counts
                    .get(&surf_slot)
                    .copied()
                    .unwrap_or(0);
                match face_stat {
                    UnknownSurfaceFaceStat::MeshSentinel => {
                        stats.mesh_surface_faces += usize::try_from(face_count).unwrap_or(0);
                    }
                    UnknownSurfaceFaceStat::Kind(kind) => {
                        if face_count > 0 {
                            *stats.unknown_surface_kinds.entry(kind.clone()).or_default() +=
                                usize::try_from(face_count).unwrap_or(0);
                        }
                    }
                }
            }
        }
        // Raw pcurve undecoded stats.
        for (_, pu) in self.state.raw_pcurve_units.iter() {
            if pu.undecoded_uses > 0 {
                *stats
                    .undecoded_pcurve_kinds
                    .entry(pu.head_name.clone())
                    .or_default() += pu.undecoded_uses;
            }
        }
        // Curve-unit stats (includes `helix_axes_assumed`, `nurbs_curves`, `procedural_curve_kinds`).
        for (_, cu) in self.state.curve_units.iter() {
            stats.merge(&cu.stats);
        }
        // Edge-unit stats.
        for (_, eu) in self.state.edge_units.iter() {
            if eu.dangling_curve_stat {
                count_kind(&mut stats.procedural_curve_kinds, "dangling-reference");
            }
            if eu.tedge_tol_unresolved {
                count_kind(
                    &mut stats.other_record_kinds,
                    crate::brep::stats::TEDGE_TOLERANCE_UNRESOLVED,
                );
            }
        }
        // Coedge-unit stats.
        for (_, ceu) in self.state.coedge_units.iter() {
            stats.merge(&ceu.stats);
        }
        self.state.stats = stats;
    }

    fn body_of_region(&self, reg_slot: i64) -> Option<i64> {
        self.state.region_units.get(&reg_slot)?.owner_body
    }

    fn body_of_shell(&self, shell_slot: i64) -> Option<i64> {
        let reg = self.state.graph.ref_at_slot(shell_slot, 7)?;
        self.body_of_region(reg)
    }

    fn body_of_face(&self, face_slot: i64) -> Option<i64> {
        let owner = self.state.graph.ref_at_slot(face_slot, 5)?;
        let shell = self
            .state
            .graph
            .subshell_ancestor_shells
            .get(&owner)
            .copied()
            .unwrap_or(owner);
        self.body_of_shell(shell)
    }

    fn body_of_coedge(&self, ce_slot: i64) -> Option<i64> {
        let lp = self.state.graph.ref_at_slot(ce_slot, 8)?;
        let face = self.state.graph.ref_at_slot(lp, 5)?;
        self.body_of_face(face)
    }

    fn insert_into_set_map(map: &mut PagedMap<i64, PagedSet<i64>>, key: i64, val: i64) {
        let mut set = map.get(&key).cloned().unwrap_or_default();
        if set.insert(val) {
            map.insert(key, set);
        }
    }

    fn remove_from_set_map(map: &mut PagedMap<i64, PagedSet<i64>>, key: i64, val: i64) {
        let Some(mut set) = map.get(&key).cloned() else {
            return;
        };
        if set.remove(&val) {
            if set.is_empty() {
                map.remove(&key);
            } else {
                map.insert(key, set);
            }
        }
    }

    fn insert_into_pair_set(
        map: &mut PagedMap<i64, PagedSet<(i64, u32)>>,
        key: i64,
        val: (i64, u32),
    ) {
        let mut set = map.get(&key).cloned().unwrap_or_default();
        if set.insert(val) {
            map.insert(key, set);
        }
    }

    fn remove_from_pair_set(
        map: &mut PagedMap<i64, PagedSet<(i64, u32)>>,
        key: i64,
        val: (i64, u32),
    ) {
        let Some(mut set) = map.get(&key).cloned() else {
            return;
        };
        if set.remove(&val) {
            if set.is_empty() {
                map.remove(&key);
            } else {
                map.insert(key, set);
            }
        }
    }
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
fn parse_entity_slot(id: &str) -> Option<i64> {
    let tail = id.rsplit_once('#')?.1;
    let num = tail.split(':').next()?;
    num.parse::<i64>().ok()
}

/// Whole-graph `Purpose::Unit` decode minted directly in `scope`
/// (`double_sided = false` constantly, matching baseline `Purpose::Unit`).
pub fn decode_whole_unit_scoped(
    ctx: &DecodeContext<'_>,
    records: &[impl AsRef<Record>],
    bytes: &[u8],
    tables: (Option<&KernelHeader>, &SubtypeTable),
    shared: Option<&StreamCarriers<'_>>,
    stream: &str,
    scope: &BrepIdScope,
) -> Result<ScopedAsmBrep, CodecError> {
    let mut brep = with_brep_namespace(scope.namespace(), || {
        decode_graph_with_workers(
            ctx,
            records,
            tables,
            stream,
            scope.format(),
            Purpose::Unit(bytes),
            (shared, 1),
        )
    })?;
    // Keep `AttributeValue::Reference` strictly source-local per §6.1!
    if let Some(ns) = scope.namespace() {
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
        // Scope `BodyNativeKey` native namespaces.
        let minter = ScopeMinter::new(scope.format(), Some(scope));
        for key in &mut brep.body_native_keys {
            key.source_namespace = minter.native_namespace().clone();
        }
    }
    brep.order = None;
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
    let mut brep = decode_graph_with_workers(
        ctx,
        records,
        tables,
        stream,
        format,
        Purpose::Unit(bytes),
        (shared, 1),
    )?;
    brep.order = None;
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
