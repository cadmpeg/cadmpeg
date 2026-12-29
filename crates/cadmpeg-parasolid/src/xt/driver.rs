// SPDX-License-Identifier: Apache-2.0
//! The shared XT decode driver.
//!
//! [`decode`] runs one neutral XT decode over the streams a host offers. The
//! host states its identity profiles, stream handles, and fixed-record
//! profile, and supplies the hooks that reach its native
//! object model, body-selection policy, source metadata, and retained-byte
//! accounting. The driver returns the neutral IR, annotations, retained
//! unknowns, ordered fact channels, and statistics. It constructs no loss note
//! and names no host format.

use crate::records::node_type;
use crate::xt::project::RingPartners;
use cadmpeg_ir::index::records::TopologyRecords;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{ArenaClass, DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis;
use cadmpeg_ir::geometry::{
    blends::BlendCrossSection,
    blends::BlendRadiusLaw,
    intersection_curves::IntcurveSupportContext,
    pcurve::{Pcurve, PcurveGeometry, PcurveNurbs},
    procedural_curves::ProceduralCurveDefinition,
    procedural_surfaces::ProceduralSurfaceDefinition,
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CurveId, Identity, PcurveId, PointId, ProceduralCurveId, ProceduralSurfaceId,
    SurfaceId, UnknownId, VertexId,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::queries::carrier_use::{drop_unused_carriers, Carrier};
use cadmpeg_ir::topology::{BodyKind, Point, Vertex};
use cadmpeg_ir::units::Tolerances;
use cadmpeg_ir::unknown::part::{Cause, GivenUpPart};
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{AnnotationBuilder, SourceObjectAssociation};

use crate::xt::carrier::blend::state_blend_supports_in_rail_order_with_solves;
use crate::xt::carrier::geometry_work::{
    lane_geometry_work_limit, model_geometry_work_limit, GeometryWorkBudget,
    MAX_ADAPTIVE_GEOMETRY_WORK, MAX_COUPLED_SUPPORT_UV_GEOMETRY_WORK,
    MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK, MAX_PCURVE_ATTACHMENT_GEOMETRY_WORK,
    MAX_PCURVE_COMPLETION_GEOMETRY_WORK, MAX_POINT_CHART_GEOMETRY_WORK,
    MAX_SERIALIZED_SUPPORT_UV_GEOMETRY_WORK, MAX_SUPPORT_UV_COMPLETION_GEOMETRY_WORK,
};
use crate::xt::carrier::intersection::chart_samples::ChartSamples;
use crate::xt::carrier::intersection::native_parameters::{solve_shared_chart_batch, PointChart};
use crate::xt::carrier::intersection::seam;
use crate::xt::carrier::intersection::{
    AbsentLimit, IntersectionCurve, SupportUv, SupportUvLane, UnchartedIntersection,
};
use crate::xt::carrier::mesh;
use crate::xt::carrier::nurbs::{CarrierRefusal, UnresolvedControls};
use crate::xt::carrier::offset::{
    first_surface_positions, intersection_side, normalize_pcurve_parameters,
    normalize_pcurve_parameters_by, saved_offset_carriers, SupportParameterMap,
    SupportParameterMaps,
};
use crate::xt::carrier::pcurves::{
    attach_deferred_fin_pcurves_with_budget_and_workers_and_solves,
    complete_intersection_pcurves_from_opposite_charts_with_budget,
    completion_transfer_budget_limit, raise_cache_tolerances_for_completed_lanes_with_workers,
    transfer_budget_exhausted, CacheRaises, EndpointWitnesses, IntersectionEntityStarts,
    IntersectionIncidenceIndex, MAX_EXACT_BOUNDARY_TRANSFER_SAMPLES,
};
use crate::xt::carrier::polyline;
use crate::xt::carrier::support_uv::{
    assign_ext11_support_uv_with_index,
    attach_completed_intersection_pcurves_for_model_with_budget,
    attach_completed_intersection_pcurves_for_stream_with_budget,
    complete_ext11_support_uv_with_budget, complete_parameterization_equivalent_support_uv,
    complete_support_uv_with_budget_and_endpoint_witnesses,
    invalidate_inconsistent_support_uv_with_validated_lanes_and_status_with_workers,
    support_uv_budget_exhausted, support_uv_completion_budget_limit,
    validate_serialized_support_uv_with_index, validated_support_uv_endpoint_witnesses,
    CompletionLedger, IntersectionCompletionSource, LaneAttemptLog, PendingExt11SupportUv,
    SerializedSupportUv, SupportUvCompletionScope, SupportUvLaneWork,
};
use crate::xt::carrier::swept::scale_is_section_radius;
use crate::xt::emitted::carrier::run_charts_through_vertices;
use crate::xt::emitted::project::BoundedChart;
use crate::xt::give_up::{give_up_record, give_up_unread, PartStream, PendingParts};
use crate::xt::graph::{ParsedStreams, StreamView};
use crate::xt::identity::{XtAnnotationSite, XtIdScope, XtIdentityKind, XtProfiles, XtScopeRole};
use crate::xt::issue::{
    CompletionBudgetStatus, GeometryWorkLimits, PcurveCompletionStatus, SupportUvPhaseStatus,
    XtCarrierCensus, XtLoss, XtProjectIssue, XtStreamCensus,
};
use crate::xt::node_kind::NodeKind;
use crate::xt::policy::{
    exactness_for, label_for, write_exactness, write_fields, EmittedProjectionHost,
    ParasolidProjectionPolicy, XtProjectionSite,
};
use crate::xt::project::{
    annotate_node, bound_trim_range_solved, canonical_pcurve_trim_range, classify_body_kinds,
    copy_endpoint_witnesses, curve_tag, decoded_tolerance, emit_topology,
    extend_endpoint_witnesses, extend_linear_pcurve_domains, finalize_point_topology,
    move_trims_into_pcurve_domains, ordered_curve_candidates, ordered_surface_candidates,
    retain_live_unknown_links, retain_unresolved_topology_carriers, surface_tag,
    unknown_stream_record, ChainCutLoops, DerivedBodyKind, OffsetEmitter, TopologyBudgets,
    TopologyLosses, TopologyProjection, TopologyStream, UnresolvedTopologyStream, XtProjectionHost,
};
use crate::xt::record::FixedLayout;
use crate::xt::topology::{
    spun_construction, CompositeCurve, Graph, Node, OffsetSurface, SweptSurface,
};
use crate::xt::transfer::coedge_curve::{attach_coedge_curves, stream_coedge_curves};
use crate::xt::transfer::extras::extras_from_records;
use crate::xt::transfer::wire::{attach_wire_topology, stream_wire};
use crate::xt::{project, XtDecode, XtKind, XtRefused, XtStream};

/// The sentinel a Parasolid record states for an absent tolerance.
///
/// A FACE record stores `-3.14158e13` when its tolerance is unset; the same
/// value marks an absent spun-surface angular limit and an absent support
/// parameter.
pub const MISSING_TOLERANCE: f64 = -31_415_800_000_000.0;

/// The stream selection a host applies before carrier construction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct XtSelection {
    /// Ordinals of the streams the selection retains.
    pub streams: BTreeSet<usize>,
}

/// The ordered per-record loss facts one decode observed.
#[derive(Debug, Default)]
pub struct XtLossFacts {
    /// Primary framing facts in stream order.
    pub primary: Vec<XtLoss>,
    /// Native and carrier-amendment facts in stream order.
    pub native: Vec<XtLoss>,
    /// Wire-topology and coedge-local curve transfer facts in stream order.
    pub transfer: Vec<XtLoss>,
}

/// Census, budget, and completion statistics of one decode.
#[derive(Debug, Default)]
pub struct XtStats {
    /// Carrier census.
    pub counts: XtCarrierCensus,
    /// Stream census.
    pub streams: XtStreamCensus,
    /// Exhaustion state of every model-wide bounded geometry phase.
    pub completion: CompletionBudgetStatus,
    /// Adaptive geometry certification stopped at its work bound.
    pub adaptive_geometry_exhausted: bool,
    /// Where the last completion attempt of each intersection lane that the
    /// decode leaves open stopped.
    pub lane_attempts: LaneAttemptLog,
    /// Completed pcurves on blends whose supports changed their order that no
    /// measurement places within the bound of their completion.
    pub unconfirmed_pcurves: usize,
    /// Intersection support pcurves cleared because their ends miss the solved
    /// intersection curve.
    pub cleared_support_pcurves: usize,
}

/// The host facts and callbacks one decode reads.
pub struct XtHost<'h> {
    /// Identity and annotation profiles every minted record reads.
    pub profiles: XtProfiles<'h>,
    /// Ordinal of the first offered stream.
    ///
    /// A host that decodes its streams in batches passes the ordinal of the
    /// batch's first stream, so identities and stream names continue across
    /// batches. A host that offers every stream once passes zero.
    pub stream_base: usize,
    /// Stream handle the host container records name.
    pub container_stream: StreamHandle,
    /// Source format of the emitted source objects.
    pub codec_format: cadmpeg_ir::design::names::CodecId,
    /// Codec name of the parts of the streams the decode gives up.
    pub part_codec: &'static str,
    /// Fixed-record profile the shared readers take.
    pub profile: &'h dyn FixedLayout,
    /// Host callbacks and host-owned decode state.
    pub hooks: &'h mut dyn XtHostHooks,
}

/// The host callbacks one decode calls.
///
/// The driver decides when each phase runs; the host decides what the phase
/// reads and retains. Every method returns the host resource refusal unchanged.
pub trait XtHostHooks {
    /// Select the streams and body images carrier construction retains.
    ///
    /// `body_node_ids` indexes every body image the parsed graphs state.
    /// `None`, the default, selects no stream over another.
    fn select_streams(
        &mut self,
        _ctx: &DecodeContext<'_>,
        _parsed: &ParsedStreams<'_>,
        _body_node_ids: &BTreeMap<BodyId, BTreeSet<u32>>,
    ) -> Result<Option<XtSelection>, CodecError> {
        Ok(None)
    }

    /// Build the source metadata of the decoded document.
    fn source_meta(&mut self, parsed: &ParsedStreams<'_>) -> Result<SourceMeta, CodecError>;

    /// The entity count that the host has charged for this document, and the
    /// operation that a refusal of the emitted entities names.
    fn admitted_entities(&mut self) -> (&mut u64, &'static str);

    /// Extract the host native object model from the streams.
    fn extract_native(
        &mut self,
        ctx: &DecodeContext<'_>,
        parsed: &mut ParsedStreams<'_>,
    ) -> Result<(), CodecError>;

    /// Apply the stored stream selection to the emitted bodies.
    fn apply_body_selection(&mut self, ir: &mut CadIr) -> Result<(), CodecError>;

    /// Attach the extracted native records to the emitted IR.
    fn attach_native(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        annotations: &mut AnnotationBuilder,
        unknowns: &mut Vec<UnknownRecord>,
    ) -> Result<(), CodecError>;

    /// Retain the bytes of one stream in its unknown record.
    fn retain_stream_data(
        &mut self,
        ctx: &DecodeContext<'_>,
        stream_index: usize,
        stream: &XtStream<'_>,
        unknown: &mut UnknownRecord,
    ) -> Result<(), CodecError>;

    /// The emitted-projection policy this host supplies, when it supplies one.
    fn projection(&self) -> Option<&dyn EmittedProjectionHost> {
        None
    }

    /// Note a REGION whose shells stay unclassified beside the roles the
    /// stored face chains prove for some of them.
    fn shell_roles_unresolved(
        &mut self,
        _region: &cadmpeg_ir::ids::RegionId,
        _proven: &[(
            cadmpeg_ir::ids::ShellId,
            crate::xt::topology::shell_roles::ShellRole,
        )],
    ) {
    }

    /// Whether an edge on an intersection chart states the chart's fit
    /// tolerance.
    fn chart_edge_tolerance(&self) -> bool {
        false
    }

    /// Whether the host completes the decoded boundary
    /// ([`crate::xt::emitted::project::site::complete_boundaries`]) and then
    /// states the uncached blend supports in rail order
    /// ([`XtDecode::state_rail_orders`]).
    /// Otherwise the decode states them in rail order.
    fn completes_boundaries(&self) -> bool {
        false
    }

    /// Whether a vertexless ring edge requires a partner FIN that names its
    /// FIN back and has the opposite sense.
    fn ring_partners(&self) -> RingPartners {
        RingPartners::Optional
    }

    /// How the end of a sheet-boundary dummy FIN whose vertex is null is
    /// read.
    fn dummy_fin_end(&self) -> crate::xt::topology::DummyFinEnd {
        crate::xt::topology::DummyFinEnd::Unread
    }

    /// How a LOOP whose FINs all state a forward link but whose forward links
    /// are not all reciprocal is read.
    fn unpaired_fin_link(&self) -> crate::xt::topology::UnpairedFinLink {
        crate::xt::topology::UnpairedFinLink::Refused
    }

    /// How an open intersection chart end whose LIMIT is absent and that no
    /// unique EDGE endpoint pair witnesses is read.
    fn absent_limit(&self) -> AbsentLimit {
        AbsentLimit::Refused
    }

    /// Whether the decode derives the intersection pcurves and support-UV
    /// lanes that the stream does not store.
    fn derive_intersection_lanes(&self) -> bool {
        true
    }

    /// Whether lane completion (`complete_stream_lanes`) can be skipped once
    /// topology projection has populated the body kinds in `bodies`.
    fn skip_lane_completion_for_bodies(&self, _bodies: &[cadmpeg_ir::topology::Body]) -> bool {
        false
    }

    /// Whether a FACE that names no LOOP and does not cover a whole closed
    /// surface is given up, and whether the faces of a SHELL that reaches no
    /// stored BODY record join one derived body, region, and shell
    /// hierarchy.
    fn requires_stored_ownership(&self) -> bool {
        false
    }

    /// Whether a FACE keeps the loops before a LOOP that is missing, that names
    /// no FACE, or that another FACE owns. The chain still fails, and the
    /// missing, unowned, or foreign LOOP is not invented.
    fn keeps_loops_before_chain_cut(&self) -> bool {
        false
    }

    /// Note that the stored ownership records of a stream do not link its
    /// faces to a body, so one body, region, and shell hierarchy is derived,
    /// with the kind `source` names.
    fn body_hierarchy_derived(&mut self, _source: DerivedBodyKind) {}

    /// The source stream name this host states, when it states one.
    fn stream_name(
        &self,
        _stream_index: usize,
        _stream: &XtStream<'_>,
    ) -> Option<cadmpeg_ir::StreamName> {
        None
    }

    /// The name of the XT stream alone that its given-up parts name, when
    /// the stream that [`Self::stream_name`] states holds more than this XT
    /// stream.
    fn part_stream_name(
        &self,
        _stream_index: usize,
        _stream: &XtStream<'_>,
    ) -> Option<cadmpeg_ir::StreamName> {
        None
    }

    /// Reserve worker threads for intersection-curve scanning while a caller
    /// shares a state-replay worker budget.
    fn fit_workers(&self, _requested: usize) -> Option<cadmpeg_core::parallelism::WorkerLease<'_>> {
        None
    }

    /// Borrow the cross-state solve memo when decoding multiple states.
    fn replay_solves(&self) -> Option<&crate::xt::emitted::replay_solves::ReplaySolves> {
        None
    }

    /// Whether this decode retains per-entity provenance annotations.
    fn record_provenance(&self) -> bool {
        true
    }

    /// Whether [`ParsedStreams`] should frame full Deltas event streams.
    /// Hosts that do not consume `parsed.deltas()` can return `false` so only
    /// the Deltas header's schema base is checked.
    fn read_deltas(&self) -> bool {
        true
    }
}

pub(crate) fn spun_frame_assumption(
    spun: &crate::xt::topology::SpunSurface,
    stream: usize,
) -> Option<XtLoss> {
    (!spun.full_revolution && spun.profile_range.is_none()).then_some(
        XtLoss::CarrierSpunFrameAssumed {
            stream,
            offset: spun.pos,
            full_revolution: spun.full_revolution,
        },
    )
}

/// The kind that a BODY `body_type` byte states (`parasolid.md` §5.3).
pub fn stored_body_kind(body_type: u8) -> Option<BodyKind> {
    match body_type {
        1 => Some(BodyKind::Solid),
        2 => Some(BodyKind::Wire),
        3 => Some(BodyKind::Sheet),
        6 => Some(BodyKind::General),
        _ => None,
    }
}

fn derived_body_kind(graph: &Graph) -> DerivedBodyKind {
    let mut kinds = graph
        .region_named_bodies()
        .into_iter()
        .filter_map(|body| graph.body_types().get(&body).copied())
        .filter_map(stored_body_kind);
    let Some(first) = kinds.next() else {
        return DerivedBodyKind::Absent;
    };
    if kinds.all(|kind| kind == first) {
        DerivedBodyKind::Agreed(first)
    } else {
        DerivedBodyKind::Disagree
    }
}

fn apply_stored_body_kinds(
    ir: &mut CadIr,
    parsed: &ParsedStreams<'_>,
    streams: &[XtStream<'_>],
    host: &XtHost<'_>,
) -> Result<(), CodecError> {
    let mut stored: HashMap<BodyId, BodyKind, cadmpeg_ir::identity_hash::FastBuildHasher> =
        HashMap::default();
    for (si, stream) in streams.iter().enumerate() {
        if stream.kind == XtKind::Preview {
            continue;
        }
        let scope = host
            .profiles
            .identity
            .scope(XtScopeRole::Stream(stream_ordinal(host.stream_base, si)?))?;
        for (&xmt, &body_type) in parsed.stream(si).graph.body_types() {
            let Some(kind) = stored_body_kind(body_type) else {
                continue;
            };
            let id: BodyId = scope
                .id_from_display_kind(host.profiles.identity.kind(XtIdentityKind::Body), xmt)?;
            stored.insert(id, kind);
        }
    }
    for body in &mut ir.geometry.bodies {
        if let Some(kind) = stored.get(&body.id) {
            body.kind = *kind;
        }
    }
    Ok(())
}

fn classify_shell_roles(
    ir: &mut CadIr,
    parsed: &ParsedStreams<'_>,
    streams: &[XtStream<'_>],
    host: &mut XtHost<'_>,
) -> Result<(), CodecError> {
    use crate::xt::topology::shell_roles::{classify_native_shells, shell_evidence};
    if !ir
        .geometry
        .regions
        .iter()
        .any(|region| region.stated_shells().nth(1).is_some())
    {
        return Ok(());
    }
    let records = TopologyRecords::new(&ir.geometry);
    let mut evidence = Vec::new();
    for (si, stream) in streams.iter().enumerate() {
        if stream.kind == XtKind::Preview {
            continue;
        }
        let scope = host
            .profiles
            .identity
            .scope(XtScopeRole::Stream(stream_ordinal(host.stream_base, si)?))?;
        let graph = &parsed.stream(si).graph;
        let mut kinds = BTreeMap::new();
        for node in graph.of_kind(NodeKind::Body) {
            let id: BodyId = scope.id_from_display_kind(
                host.profiles.identity.kind(XtIdentityKind::Body),
                node.xmt(),
            )?;
            let Some(kind) = records.bodies(id.as_str()).map(|body| body.kind) else {
                continue;
            };
            let stored = graph
                .body_types()
                .get(&node.xmt())
                .and_then(|body_type| stored_body_kind(*body_type))
                .unwrap_or(kind);
            kinds.insert(node.xmt(), stored);
        }
        if !kinds.is_empty() {
            evidence.push((scope, shell_evidence(graph, &kinds)));
        }
    }
    let mut reported = BTreeSet::new();
    for (scope, evidence) in evidence {
        let unresolved = classify_native_shells(
            &mut ir.geometry.regions,
            &evidence,
            &scope,
            host.profiles.identity.kind(XtIdentityKind::Region),
            host.profiles.identity.kind(XtIdentityKind::Shell),
        )?;
        for (region, proven) in unresolved {
            host.hooks.shell_roles_unresolved(&region, &proven);
            reported.insert(region);
        }
    }
    for region in &ir.geometry.regions {
        if matches!(
            region.unstated,
            Some(cadmpeg_ir::topology::RegionUnstated::Unclassified { .. })
        ) && !reported.contains(&region.id)
        {
            host.hooks.shell_roles_unresolved(&region.id, &[]);
        }
    }
    Ok(())
}

struct DecodeBudgets<'c> {
    transfer_limit: usize,
    support_uv_limit: usize,
    geometry_limits: GeometryWorkLimits,
    exact_transfer_budget: WorkBudget,
    transfer_budget: WorkBudget,
    support_uv_validation_budget: WorkBudget,
    support_budget: WorkBudget,
    coupled_support_budget: WorkBudget,
    adaptive_geometry_budget: GeometryWorkBudget<'c>,
    point_chart_geometry_budget: GeometryWorkBudget<'c>,
    completion_geometry_budget: GeometryWorkBudget<'c>,
    attachment_geometry_budget: GeometryWorkBudget<'c>,
    fin_pcurve_check_budget: GeometryWorkBudget<'c>,
    support_uv_geometry_budget: GeometryWorkBudget<'c>,
    coupled_support_uv_geometry_budget: GeometryWorkBudget<'c>,
    serialized_support_uv_geometry_budget: GeometryWorkBudget<'c>,
    completion_ledger: CompletionLedger,
}

impl DecodeBudgets<'_> {
    fn clear_blend_frame_caches(&self) {
        self.adaptive_geometry_budget.clear_blend_frame_cache();
        self.point_chart_geometry_budget.clear_blend_frame_cache();
        self.completion_geometry_budget.clear_blend_frame_cache();
        self.attachment_geometry_budget.clear_blend_frame_cache();
        self.fin_pcurve_check_budget.clear_blend_frame_cache();
        self.support_uv_geometry_budget.clear_blend_frame_cache();
        self.coupled_support_uv_geometry_budget
            .clear_blend_frame_cache();
        self.serialized_support_uv_geometry_budget
            .clear_blend_frame_cache();
    }
}

struct DecodeState {
    ir: CadIr,
    annotations: AnnotationBuilder,
    unknowns: Vec<UnknownRecord>,
    stream_unknowns: Vec<(usize, usize)>,
    counts: XtCarrierCensus,
    native_facts: Vec<XtLoss>,
    projection_issues: Vec<XtProjectIssue>,
    given_up: Vec<GivenUpPart>,
    parts: PendingParts,
    stored_resolutions: BTreeMap<BodyId, Option<f64>>,
    stream_tolerances: BTreeMap<usize, Tolerances>,
    derived_bodies: Vec<(BodyId, DerivedBodyKind)>,
    completion_streams: Vec<(usize, usize, StreamHandle)>,
    model_endpoint_witnesses: EndpointWitnesses,
    support_uv_lane_geometry_exhausted: bool,
    chart_edges: BTreeMap<cadmpeg_ir::ids::EdgeId, Option<cadmpeg_ir::scalar::PositiveLength>>,
    bounded_trims: Vec<(CurveId, ProceduralCurveId, f64)>,
    completed_rail_orders: crate::xt::carrier::blend::CompletedRailOrders,
    blend_boundaries: BlendBoundaries,
    record_provenance: bool,
}

struct StreamPass<'p, 'h> {
    host: &'p XtHost<'h>,
    projection: &'p dyn EmittedProjectionHost,
    projection_host: &'p XtProjectionHost<'p>,
    container_scope: &'p XtIdScope,
    si: usize,
    ordinal: usize,
    scope: XtIdScope,
    stream: &'p XtStream<'p>,
    view: &'p StreamView<'p>,
    source_stream: StreamHandle,
}

#[derive(Default)]
struct StreamCarriers {
    points_by_xmt: BTreeMap<u32, PointId>,
    surfaces_by_xmt: BTreeMap<u32, SurfaceId>,
    curves_by_xmt: BTreeMap<u32, CurveId>,
    reversed_curves: BTreeSet<u32>,
    pcurves_by_xmt: BTreeMap<u32, PcurveId>,
    pcurve_supports_by_xmt: BTreeMap<u32, SurfaceId>,
    trim_ranges: BTreeMap<u32, [f64; 2]>,
    extended_pcurve_domains: BTreeMap<PcurveId, [f64; 2]>,
    pending_blend_supports: Vec<(usize, [u32; 2], [f64; 2])>,
    pending_blend_spines: Vec<(usize, u32)>,
    pending_ext11_support_uv: Vec<PendingExt11SupportUv>,
    validated_support_uv_lanes: BTreeSet<(ProceduralCurveId, usize)>,
    chart_fit_tolerances: BTreeMap<CurveId, f64>,
    pending_intersection_supports: Vec<(ProceduralCurveId, usize, u32)>,
    /// The charts that store points alone (`xyz3`).
    point_charts: Vec<StreamPointChart>,
    /// Charts whose `base_scale` preamble field was the null sentinel and
    /// defaulted to unit metre chord speed (`1.0`).
    assumed_base_scale_charts: BTreeSet<CurveId>,
    /// The closed charts that start at another point than the stored one and
    /// keep the chord parameters, on which a trimmed curve is not to be read.
    turned_chord_charts: BTreeSet<CurveId>,
    normalized_pcurves: BTreeSet<PcurveId>,
    invalid_pcurves: BTreeSet<PcurveId>,
}

/// A chart that states no parameters, waiting for the supports that give them.
struct StreamPointChart {
    curve: CurveId,
    construction: ProceduralCurveId,
    supports: [Option<crate::xmt::NonNullXmt>; 2],
    chart: PointChart,
}

impl StreamCarriers {
    fn bindings(&mut self) -> CarrierBindings<'_> {
        CarrierBindings {
            surfaces: &self.surfaces_by_xmt,
            curves: &mut self.curves_by_xmt,
            pcurves: &mut self.pcurves_by_xmt,
            pcurve_supports: &mut self.pcurve_supports_by_xmt,
            trim_ranges: &mut self.trim_ranges,
            normalized_pcurves: &mut self.normalized_pcurves,
            invalid_pcurves: &mut self.invalid_pcurves,
        }
    }
}

struct StreamIntersections {
    constructions: Vec<CompositeCurve>,
    charted: BTreeMap<u32, IntersectionCurve>,
    uncharted: BTreeMap<u32, UnchartedIntersection>,
    support_uv: BTreeMap<u32, SupportUv>,
}

/// Decode the offered streams into one neutral XT result.
///
/// Returns [`XtRefused`] with the carrier records it gave up when no carrier
/// of any kind passes its gate, so the caller can fall back to a metadata
/// decode.
///
/// # Errors
///
/// Returns the host resource refusal when a bounded read or allocation fails,
/// and the shared error when a minted identity or a carrier constructor does
/// not admit.
pub fn decode(
    ctx: &DecodeContext<'_>,
    streams: &[XtStream<'_>],
    host: &mut XtHost<'_>,
) -> Result<Result<XtDecode, XtRefused>, CodecError> {
    let parsed = ParsedStreams::parse_reading_with_deltas(
        streams,
        host.profile,
        host.hooks.absent_limit(),
        host.hooks.read_deltas(),
    )?;
    decode_parsed(ctx, streams, host, parsed)
}

/// Decode a replayed partition from its checked record sequence.
///
/// # Errors
///
/// Returns the same refusals as [`decode`], or a malformed input error if
/// the records belong to a different stream.
pub fn decode_partition<'a>(
    ctx: &DecodeContext<'_>,
    stream: &XtStream<'a>,
    records: crate::records::PrimaryRecords<'a>,
    host: &mut XtHost<'_>,
) -> Result<Result<XtDecode, XtRefused>, CodecError> {
    if stream.kind != XtKind::Partition || !std::ptr::eq(stream.bytes, records.source()) {
        return Err(CodecError::malformed(
            "XT records do not frame this partition",
        ));
    }
    let parsed = ParsedStreams::partition(records, host.profile, host.hooks.absent_limit())?;
    decode_parsed(ctx, std::slice::from_ref(stream), host, parsed)
}

fn decode_parsed<'a>(
    ctx: &DecodeContext<'_>,
    streams: &[XtStream<'a>],
    host: &mut XtHost<'_>,
    mut parsed: ParsedStreams<'a>,
) -> Result<Result<XtDecode, XtRefused>, CodecError> {
    let mut body_node_ids = BTreeMap::new();
    let primary_facts: Vec<XtLoss> = parsed.primary_facts();
    let mut state = DecodeState {
        ir: CadIr::empty(),
        annotations: AnnotationBuilder::new(),
        unknowns: Vec::new(),
        stream_unknowns: Vec::new(),
        counts: XtCarrierCensus::default(),
        native_facts: Vec::new(),
        projection_issues: Vec::new(),
        given_up: Vec::new(),
        parts: PendingParts::new(host.part_codec),
        stored_resolutions: BTreeMap::new(),
        stream_tolerances: BTreeMap::new(),
        derived_bodies: Vec::new(),
        completion_streams: Vec::new(),
        model_endpoint_witnesses: EndpointWitnesses::new(),
        support_uv_lane_geometry_exhausted: false,
        chart_edges: BTreeMap::new(),
        blend_boundaries: BlendBoundaries::default(),
        bounded_trims: Vec::new(),
        completed_rail_orders: crate::xt::carrier::blend::CompletedRailOrders::default(),
        record_provenance: host.hooks.record_provenance(),
    };
    let part_streams = part_streams(host, streams)?;
    give_up_unread(
        &parsed,
        streams,
        &part_streams,
        host.profile,
        &mut state.parts,
    )?;
    for (si, stream) in streams.iter().enumerate() {
        if stream.kind == XtKind::Preview {
            continue;
        }
        let ordinal = stream_ordinal(host.stream_base, si)?;
        let scope = host.profiles.identity.scope(XtScopeRole::Stream(ordinal))?;
        for (body, nodes) in crate::xt::topology::body_node_ids(
            &parsed.stream(si).graph,
            &scope,
            host.profiles.identity.kind(XtIdentityKind::Body),
        )? {
            body_node_ids.insert(body, nodes);
        }
    }
    let selection = host.hooks.select_streams(ctx, &parsed, &body_node_ids)?;
    let budgets = plan_budgets(ctx, streams, &parsed, selection.as_ref());
    {
        let host: &XtHost<'_> = host;
        let container_scope = host.profiles.identity.scope(XtScopeRole::Container)?;
        let fallback_projection = ParasolidProjectionPolicy::new(host.profiles);
        let projection: &dyn EmittedProjectionHost = match host.hooks.projection() {
            Some(projection) => projection,
            None => &fallback_projection,
        };
        let projection_host = XtProjectionHost {
            profiles: host.profiles,
            projection,
            container_stream: host.container_stream.clone(),
            chart_edge_tolerance: host.hooks.chart_edge_tolerance(),
            ring_partners: host.hooks.ring_partners(),
            unpaired_fin_link: host.hooks.unpaired_fin_link(),
            dummy_fin_end: host.hooks.dummy_fin_end(),
            derive_intersection_lanes: host.hooks.derive_intersection_lanes(),
            stored_ownership: host.hooks.requires_stored_ownership(),
            chain_cut_loops: if host.hooks.keeps_loops_before_chain_cut() {
                ChainCutLoops::Keep
            } else {
                ChainCutLoops::Drop
            },
        };
        for (si, stream) in streams.iter().enumerate() {
            if stream.kind == XtKind::Preview {
                continue;
            }
            let ordinal = stream_ordinal(host.stream_base, si)?;
            let scope = host.profiles.identity.scope(XtScopeRole::Stream(ordinal))?;
            budgets.clear_blend_frame_caches();
            if selection
                .as_ref()
                .is_some_and(|selected| !selected.streams.contains(&si))
            {
                retain_stream(
                    &mut state,
                    host,
                    projection,
                    &container_scope,
                    (si, ordinal),
                    stream,
                    Vec::new(),
                )?;
                continue;
            }
            let part_stream = part_streams
                .iter()
                .find(|part_stream| part_stream.index == si)
                .ok_or_else(|| {
                    CodecError::malformed(format_args!("XT stream #{si} has no name"))
                })?;
            decode_stream(
                ctx,
                &mut state,
                &parsed,
                &budgets,
                &StreamPass {
                    host,
                    projection,
                    projection_host: &projection_host,
                    container_scope: &container_scope,
                    si,
                    ordinal,
                    scope,
                    stream,
                    view: parsed.stream(si),
                    source_stream: StreamHandle::new(part_stream.name.clone()),
                },
                part_stream,
            )?;
        }
    }
    complete_model_lanes(&mut state, host, &parsed, &budgets)?;
    finish_decode(
        ctx,
        streams,
        host,
        &mut parsed,
        state,
        budgets,
        primary_facts,
    )
}

fn plan_budgets<'c>(
    ctx: &'c DecodeContext<'_>,
    streams: &[XtStream<'_>],
    parsed: &ParsedStreams<'_>,
    selection: Option<&XtSelection>,
) -> DecodeBudgets<'c> {
    let (chart_count, chart_sample_count, geometry_record_count) = streams
        .iter()
        .enumerate()
        .filter(|(si, stream)| {
            stream.kind != XtKind::Preview
                && selection.is_none_or(|selected| selected.streams.contains(si))
        })
        .map(|(si, _)| {
            let view = parsed.stream(si);
            (
                view.intersections.curves.len(),
                view.intersections
                    .curves
                    .iter()
                    .map(|curve| curve.samples.len())
                    .sum::<usize>(),
                view.graph.node_count(),
            )
        })
        .fold(
            (0_usize, 0_usize, 0_usize),
            |(charts, samples, records), (stream_charts, stream_samples, stream_records)| {
                (
                    charts + stream_charts,
                    samples + stream_samples,
                    records + stream_records,
                )
            },
        );
    let transfer_limit = completion_transfer_budget_limit(chart_count);
    let support_uv_limit = support_uv_completion_budget_limit(chart_sample_count);
    let geometry_limits = GeometryWorkLimits {
        adaptive: model_geometry_work_limit(MAX_ADAPTIVE_GEOMETRY_WORK, geometry_record_count),
        pcurve_completion: lane_geometry_work_limit(
            MAX_PCURVE_COMPLETION_GEOMETRY_WORK,
            geometry_record_count,
            chart_count,
        ),
        pcurve_attachment: lane_geometry_work_limit(
            MAX_PCURVE_ATTACHMENT_GEOMETRY_WORK,
            geometry_record_count,
            chart_count,
        ),
        serialized_support_uv: lane_geometry_work_limit(
            MAX_SERIALIZED_SUPPORT_UV_GEOMETRY_WORK,
            geometry_record_count,
            chart_count,
        ),
        support_uv_completion: lane_geometry_work_limit(
            MAX_SUPPORT_UV_COMPLETION_GEOMETRY_WORK,
            geometry_record_count,
            chart_count,
        ),
        coupled_support_uv: lane_geometry_work_limit(
            MAX_COUPLED_SUPPORT_UV_GEOMETRY_WORK,
            geometry_record_count,
            chart_count,
        ),
    };
    let exact_transfer_budget = WorkBudget::new(MAX_EXACT_BOUNDARY_TRANSFER_SAMPLES);
    let transfer_budget = WorkBudget::new(transfer_limit);
    let support_uv_validation_budget = WorkBudget::new(support_uv_limit);
    let support_budget = WorkBudget::new(support_uv_limit);
    let coupled_support_budget = WorkBudget::new(support_uv_limit);
    let adaptive_geometry_budget = GeometryWorkBudget::from_context(ctx, geometry_limits.adaptive);
    let point_chart_geometry_budget = adaptive_geometry_budget.phase(MAX_POINT_CHART_GEOMETRY_WORK);
    let completion_geometry_budget =
        GeometryWorkBudget::from_context(ctx, geometry_limits.pcurve_completion);
    let attachment_geometry_budget =
        GeometryWorkBudget::from_context(ctx, geometry_limits.pcurve_attachment);
    let fin_pcurve_check_budget =
        GeometryWorkBudget::from_context(ctx, MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK);
    let support_uv_geometry_budget =
        GeometryWorkBudget::from_context(ctx, geometry_limits.support_uv_completion);
    let coupled_support_uv_geometry_budget =
        GeometryWorkBudget::from_context(ctx, geometry_limits.coupled_support_uv);
    let serialized_support_uv_geometry_budget =
        GeometryWorkBudget::from_context(ctx, geometry_limits.serialized_support_uv);
    DecodeBudgets {
        transfer_limit,
        support_uv_limit,
        geometry_limits,
        exact_transfer_budget,
        transfer_budget,
        support_uv_validation_budget,
        support_budget,
        coupled_support_budget,
        adaptive_geometry_budget,
        point_chart_geometry_budget,
        completion_geometry_budget,
        attachment_geometry_budget,
        fin_pcurve_check_budget,
        support_uv_geometry_budget,
        coupled_support_uv_geometry_budget,
        serialized_support_uv_geometry_budget,
        completion_ledger: CompletionLedger::default(),
    }
}

fn retain_stream(
    state: &mut DecodeState,
    host: &XtHost<'_>,
    projection: &dyn EmittedProjectionHost,
    container_scope: &XtIdScope,
    (si, ordinal): (usize, usize),
    stream: &XtStream<'_>,
    links: Vec<String>,
) -> Result<(), CodecError> {
    let DecodeState {
        annotations,
        unknowns,
        stream_unknowns,
        ..
    } = state;
    let unknown_index = unknowns.len();
    let mut unknown = unknown_stream_record(
        container_scope,
        host.profiles.identity.kind(XtIdentityKind::RetainedStream),
        ordinal,
        stream.origin.offset,
        stream.bytes,
        None,
    )?;
    *unknown.links_mut() = links;
    let record_provenance = state.record_provenance;
    if record_provenance {
        annotations.note(
            unknown.id(),
            &host.container_stream,
            cadmpeg_core::decode::u64_from_index(stream.origin.offset),
            Some(stream.kind.label()),
        );
    }
    write_exactness(
        annotations,
        projection,
        XtProjectionSite::RetainedStream,
        unknown.id(),
    );
    unknowns.push(unknown.with_untyped([ArenaClass::Model]));
    stream_unknowns.push((si, unknown_index));
    Ok(())
}

fn decode_stream(
    ctx: &DecodeContext<'_>,
    state: &mut DecodeState,
    parsed: &ParsedStreams<'_>,
    budgets: &DecodeBudgets<'_>,
    pass: &StreamPass<'_, '_>,
    part_stream: &PartStream,
) -> Result<(), CodecError> {
    let accumulated_geometry = std::mem::take(&mut state.ir.geometry);
    let accumulated_model = std::mem::take(&mut state.ir.model);
    let mut procedural_admission =
        cadmpeg_ir::brep::procedural::ProceduralIndex::new(&state.ir.geometry);
    let mut intersection_index = IntersectionIncidenceIndex::default();
    let parsed_nurbs = match pass.host.hooks.replay_solves() {
        Some(solves) => {
            let key = parsed_nurbs_cache_key(pass.view, pass.host);
            solves.parsed_nurbs(ctx, key, || parsed.parse_nurbs(pass.si, pass.host.profile))
        }
        None => std::sync::Arc::new(parsed.parse_nurbs(pass.si, pass.host.profile)),
    };
    let mut refused_carriers = give_up_refused_carriers(
        ctx,
        state,
        pass,
        part_stream,
        (&parsed_nurbs.refusals, &parsed_nurbs.unresolved_controls),
    )?;
    state
        .completion_streams
        .push((pass.si, pass.ordinal, pass.source_stream.clone()));
    read_stream_tolerances(state, pass)?;
    let mut carriers = StreamCarriers::default();
    let first_surface = state.ir.geometry.surfaces.len();
    let first_curve = state.ir.geometry.curves.len();
    let procedural_start = state.ir.geometry.procedural_curves.len();
    emit_points_and_surfaces(state, pass, &mut carriers, &parsed_nurbs.surfaces)?;
    let saved_offset_carriers = saved_offset_carriers(
        &state.ir,
        &pass.view.graph,
        &pass.view.offset_surfaces,
        &carriers.surfaces_by_xmt,
        state.ir.tolerances.linear,
        &budgets.adaptive_geometry_budget,
        pass.host.hooks.replay_solves(),
    )?;
    let offsets = &pass.view.offset_surfaces;
    let mut pending_offsets: Vec<(usize, OffsetSurface)> =
        referenced_first(offsets.iter().map(|offset| offset.xmt), |index| {
            [Some(offsets[index].state.support())]
        })
        .into_iter()
        .map(|index| (index, offsets[index]))
        .collect();
    let mut emitter = StreamEmitter {
        state,
        pass,
        carriers: &mut carriers,
        procedural_admission: &mut procedural_admission,
    };
    emitter.resolve_stream_offsets(&saved_offset_carriers, &mut pending_offsets)?;
    emitter.emit_blend_surfaces()?;
    attach_blend_supports(
        &mut emitter.state.ir,
        &emitter.carriers.pending_blend_supports,
        &emitter.carriers.surfaces_by_xmt,
    );
    emit_curves(
        emitter.state,
        emitter.pass,
        emitter.carriers,
        &parsed_nurbs.curves,
        &parsed_nurbs.pcurves,
    )?;
    let intersections = scan_intersections(emitter.state, emitter.pass, emitter.carriers, budgets)?;
    emit_intersections(
        emitter.state,
        emitter.pass,
        emitter.carriers,
        emitter.procedural_admission,
        intersections,
    )?;
    bind_blend_spines(emitter.state, emitter.carriers);
    bind_trims_and_surface_curves(
        &mut emitter.state.ir,
        emitter.pass.view,
        &mut emitter.carriers.bindings(),
        SupportPass::Defer,
    );
    emitter.emit_swept_and_spun_surfaces(ctx)?;
    let shaded_meshes = emit_meshes(emitter.state, emitter.pass, emitter.carriers)?;
    emitter.resolve_stream_offsets(&saved_offset_carriers, &mut pending_offsets)?;
    for (_, offset) in pending_offsets {
        let why = format!(
            "parasolid#{} OFFSET_SURF at byte {} names support {}, which no surface resolves; \
             the surface is not emitted.",
            pass.ordinal,
            offset.pos,
            offset.state.support()
        );
        refused_carriers.extend([give_up_carrier(
            ctx,
            state,
            pass,
            part_stream,
            offset.pos,
            (Cause::Undecoded, why),
        )?]);
    }
    // A blend reads as a rolling ball only with both supports.
    attach_blend_supports(
        &mut state.ir,
        &carriers.pending_blend_supports,
        &carriers.surfaces_by_xmt,
    );
    set_point_chart_parameters(state, pass, &mut carriers, budgets)?;
    bind_trims_and_surface_curves(
        &mut state.ir,
        pass.view,
        &mut carriers.bindings(),
        SupportPass::Final,
    );
    settle_stream_carriers(ctx, state, pass, &mut carriers, &mut intersection_index)?;
    let stated_lanes =
        crate::xt::carrier::blend::CompletedRailOrders::stated_lanes(&state.ir, procedural_start);
    // An EDGE runs against a type-59 BLEND_BOUND curve whose common-header
    // sense is `-` (§5.3), as it does against any other curve.
    if let Some(primary) = parsed.primary(pass.si) {
        carriers.reversed_curves.extend(
            primary
                .nodes()
                .filter(|node| {
                    node.kind() == node_type::BLEND_BOUND && node.char("sense") == Some(b'-')
                })
                .map(|node| node.index()),
        );
    }
    let (topology_projection, intersection_starts) = project_stream_topology(
        ctx,
        state,
        pass,
        &carriers,
        budgets,
        &mut intersection_index,
        (&refused_carriers, part_stream, procedural_start),
    )?;
    if !pass
        .host
        .hooks
        .skip_lane_completion_for_bodies(&state.ir.geometry.bodies)
    {
        complete_stream_lanes(
            ctx,
            state,
            pass,
            &carriers,
            budgets,
            topology_projection,
            (first_surface, intersection_starts, &stated_lanes),
        )?;
    }
    if let Some(primary) = parsed.primary(pass.si) {
        collect_blend_boundaries(state, pass, &carriers, primary)?;
    }
    let geometry = &state.ir.geometry;
    let links = geometry.surfaces[first_surface..]
        .iter()
        .map(|surface| surface.id.as_str().to_owned())
        .chain(
            geometry.curves[first_curve..]
                .iter()
                .map(|curve| curve.id.as_str().to_owned()),
        )
        .collect();
    retain_stream(
        state,
        pass.host,
        pass.projection,
        pass.container_scope,
        (pass.si, pass.ordinal),
        pass.stream,
        links,
    )?;
    complete_parameterization_equivalent_support_uv(&mut state.ir)?;
    drop(procedural_admission);
    let ir = &mut state.ir;
    let shaded = mesh::tessellations(&ir.geometry, shaded_meshes)?;
    ir.model.tessellations.extend(shaded);
    let stream_geometry = std::mem::replace(&mut ir.geometry, accumulated_geometry);
    let stream_model = std::mem::replace(&mut ir.model, accumulated_model);
    ir.try_append(
        stream_geometry,
        stream_model,
        cadmpeg_ir::native::Native::default(),
        |_| Ok(Ok::<(), std::convert::Infallible>(())),
    )?
    .unwrap_or_else(|never| match never {});
    Ok(())
}

fn blend_boundary_curve(
    geometry: &SurfaceGeometry,
    boundary: u16,
) -> Option<cadmpeg_ir::geometry::nurbs::NurbsCurve> {
    let SolvedSurfaceGeometry::Nurbs(surface) = geometry.solved()? else {
        return None;
    };
    let upper = match boundary {
        0 => false,
        1 => true,
        _ => return None,
    };
    let knots = surface.v_knots().as_slice();
    if knots.first() != Some(&0.0) || knots.last() != Some(&1.0) {
        return None;
    }
    surface.clamped_border(SurfaceParameterAxis::V, upper)
}

/// Blend boundaries waiting for the host's solved-cache completion pass.
#[derive(Debug, Default)]
pub struct BlendBoundaries(Vec<PendingBlendBoundary>);

#[derive(Debug)]
struct PendingBlendBoundary {
    surface: Option<SurfaceId>,
    curve: CurveId,
    boundary: Option<u16>,
    source: StreamHandle,
    offset: usize,
    retained_stream: UnknownId,
}

fn collect_blend_boundaries(
    state: &mut DecodeState,
    pass: &StreamPass<'_, '_>,
    carriers: &StreamCarriers,
    primary: &crate::records::PrimaryRecords<'_>,
) -> Result<(), CodecError> {
    let host = pass.host;
    for bound in primary
        .nodes()
        .filter(|node| node.kind() == node_type::BLEND_BOUND)
    {
        let surface = bound
            .pointer("blend")
            .filter(|xmt| {
                pass.view
                    .blend_surfaces
                    .iter()
                    .any(|blend| blend.xmt == *xmt)
            })
            .and_then(|xmt| carriers.surfaces_by_xmt.get(&xmt))
            .cloned();
        let curve = pass.scope.id_from_display_kind(
            host.profiles.identity.kind(XtIdentityKind::UnresolvedCurve),
            format_args!("unknown-{}", bound.index()),
        )?;
        let retained_stream = pass.container_scope.id_from_display_kind(
            host.profiles.identity.kind(XtIdentityKind::RetainedStream),
            pass.ordinal,
        )?;
        state.blend_boundaries.0.push(PendingBlendBoundary {
            surface,
            curve,
            boundary: bound.short("boundary"),
            source: pass.source_stream.clone(),
            offset: bound.range().start,
            retained_stream,
        });
    }
    Ok(())
}

/// Transfer blend boundaries after the host has completed its blend caches.
pub fn complete_blend_boundaries(
    ctx: &DecodeContext<'_>,
    decode: &mut XtDecode,
) -> Result<(), CodecError> {
    use cadmpeg_ir::schema::rewrite::typed::RewriteIdentities;

    if decode.blend_boundaries.0.is_empty() {
        return Ok(());
    }
    let mut consumers = BTreeSet::new();
    let mut collect = |id: &str| {
        consumers.insert(id.to_owned());
        Ok(())
    };
    let geometry = &decode.ir.geometry;
    geometry
        .edges
        .visit_identity_references(ctx, &mut collect)?;
    geometry
        .coedges
        .visit_identity_references(ctx, &mut collect)?;
    geometry
        .pcurves
        .visit_identity_references(ctx, &mut collect)?;
    geometry
        .surfaces
        .visit_identity_references(ctx, &mut collect)?;
    geometry
        .procedural_curves
        .visit_identity_references(ctx, &mut collect)?;
    geometry
        .procedural_surfaces
        .visit_identity_references(ctx, &mut collect)?;
    for curve in &geometry.curves {
        curve
            .geometry
            .visit_identity_references(ctx, &mut collect)?;
    }
    let surfaces: BTreeMap<_, _> = decode
        .ir
        .geometry
        .surfaces
        .iter()
        .map(|surface| (&surface.id, &surface.geometry))
        .collect();
    let mut curves: BTreeMap<_, _> = decode
        .ir
        .geometry
        .curves
        .iter_mut()
        .map(|curve| (curve.id.clone(), curve))
        .collect();
    let mut annotations = AnnotationBuilder::resume(std::mem::take(&mut decode.annotations));
    for bound in std::mem::take(&mut decode.blend_boundaries).0 {
        if !consumers.contains(bound.curve.as_str()) {
            continue;
        }
        let Some(carrier) = curves.get_mut(&bound.curve) else {
            continue;
        };
        if !matches!(
            carrier.geometry.solved(),
            Some(SolvedCurveGeometry::Unknown { .. })
        ) {
            continue;
        }
        let geometry = bound
            .surface
            .as_ref()
            .and_then(|id| surfaces.get(id).copied())
            .zip(bound.boundary)
            .and_then(|(geometry, boundary)| blend_boundary_curve(geometry, boundary));
        let Some(geometry) = geometry else {
            continue;
        };
        annotations.note(
            &bound.curve,
            &bound.source,
            cadmpeg_core::decode::u64_from_index(bound.offset),
            Some("BLEND_BOUND"),
        );
        annotations.exactness(
            &bound.curve,
            crate::xt::policy::XtExactness::Derived.into_ir(),
        );
        for record in &mut decode.unknowns {
            if record.id() == &bound.retained_stream {
                record.links_mut().push(bound.curve.as_str().to_owned());
            }
        }
        carrier.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(geometry));
        decode.stats.counts.nurbs_curves += 1;
    }
    decode.annotations = annotations.build();
    Ok(())
}

fn give_up_refused_carriers(
    ctx: &DecodeContext<'_>,
    state: &mut DecodeState,
    pass: &StreamPass<'_, '_>,
    part_stream: &PartStream,
    (nurbs_refusals, unresolved_controls): (&[CarrierRefusal], &[UnresolvedControls]),
) -> Result<BTreeMap<u32, Identity>, CodecError> {
    let ordinal = pass.ordinal;
    nurbs_refusals
        .iter()
        .map(|refusal| (refusal.pos, refusal.give_up(ordinal)))
        .chain(
            unresolved_controls
                .iter()
                .map(|carrier| (carrier.pos, carrier.give_up(ordinal))),
        )
        .chain(
            project::surface_refusals(ordinal, &pass.view.graph)
                .into_iter()
                .map(|(node, cause, why)| (node.pos(), (cause, why))),
        )
        .map(|(pos, why)| give_up_carrier(ctx, state, pass, part_stream, pos, why))
        .collect()
}

fn give_up_carrier(
    ctx: &DecodeContext<'_>,
    state: &mut DecodeState,
    pass: &StreamPass<'_, '_>,
    part_stream: &PartStream,
    pos: usize,
    why: (Cause, String),
) -> Result<(u32, Identity), CodecError> {
    let node = pass.view.graph.at_pos(pos).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "parasolid#{} refused carrier at byte {pos} is not a graph record",
            pass.ordinal
        ))
    })?;
    let part = give_up_record(ctx, pass.host.part_codec, part_stream, node, why)?;
    let refused = (node.xmt(), Identity::from(part.id().clone()));
    state.given_up.push(part);
    Ok(refused)
}

fn read_stream_tolerances(
    state: &mut DecodeState,
    pass: &StreamPass<'_, '_>,
) -> Result<(), CodecError> {
    let DecodeState {
        ir,
        stored_resolutions,
        stream_tolerances,
        ..
    } = state;
    let si = pass.si;
    let host = pass.host;
    let view = pass.view;
    let graph = &view.graph;
    let scope = &pass.scope;
    let mut stream_precisions = Vec::new();
    let named_bodies = graph
        .of_kind(NodeKind::Shell)
        .filter_map(|shell| Some(u32::from(shell.shell_fields()?.body?)))
        .collect::<BTreeSet<_>>();
    for body_xmt in named_bodies {
        let body: BodyId = scope
            .id_from_display_kind(host.profiles.identity.kind(XtIdentityKind::Body), body_xmt)?;
        let res_linear = graph.body_linear_resolutions().get(&body_xmt).copied();
        stream_precisions.extend(res_linear.and_then(crate::precision::linear_precision));
        stored_resolutions.insert(body, res_linear);
    }
    ir.tolerances = crate::precision::part_tolerances(stream_precisions);
    stream_tolerances.insert(si, ir.tolerances);
    Ok(())
}

fn emit_points_and_surfaces(
    state: &mut DecodeState,
    pass: &StreamPass<'_, '_>,
    carriers: &mut StreamCarriers,
    nurbs_surfaces: &[crate::xt::carrier::nurbs::Surface],
) -> Result<(), CodecError> {
    let DecodeState {
        ir,
        annotations,
        counts,
        record_provenance,
        ..
    } = state;
    let host = pass.host;
    let projection = pass.projection;
    let view = pass.view;
    let graph = &view.graph;
    let scope = &pass.scope;
    let source_stream = &pass.source_stream;
    let StreamCarriers {
        points_by_xmt,
        surfaces_by_xmt,
        ..
    } = carriers;
    points_by_xmt.extend(crate::xt::transfer::insert_point_carriers(
        graph,
        scope,
        host.profiles.identity,
        |pid, key, position, node| {
            let vid: VertexId = scope.id_from_display_kind(
                host.profiles.identity.kind(XtIdentityKind::VertexCarrier),
                key,
            )?;
            annotate_node(
                annotations,
                &pid,
                source_stream,
                node,
                label_for(projection, XtProjectionSite::Point, "POINT"),
            );
            write_fields(annotations, projection, XtProjectionSite::Point, &pid)?;

            ir.geometry
                .points
                .push(Point::new(pid.clone(), position, None));

            ir.geometry
                .vertices
                .push(Vertex::new(vid.clone(), pid.clone()));
            counts.points += 1;
            Ok(pid)
        },
    )?);
    for (fi, (geometry, node)) in ordered_surface_candidates(graph).into_iter().enumerate() {
        match &geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)) => counts.planes += 1,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_)) => {
                counts.cylinders += 1;
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_)) => counts.cones += 1,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_)) => counts.spheres += 1,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_)) => counts.tori += 1,
            SurfaceGeometry::Solved(
                SolvedSurfaceGeometry::Nurbs(_)
                | SolvedSurfaceGeometry::Polygonal(_)
                | SolvedSurfaceGeometry::Transformed(_)
                | SolvedSurfaceGeometry::Unknown { .. },
            )
            | SurfaceGeometry::Procedural { .. } => {}
        }
        let id: SurfaceId = scope.id_from_display_kind(
            host.profiles.identity.kind(XtIdentityKind::Surface),
            host.profiles.identity.carrier_key(fi, Some(node.xmt())),
        )?;
        annotate_node(
            annotations,
            &id,
            source_stream,
            node,
            surface_tag(
                host.profiles.annotation,
                geometry.solved().ok_or_else(|| {
                    cadmpeg_core::CodecError::NotImplemented(
                        "carrier has no solved geometry".into(),
                    )
                })?,
            ),
        );
        write_fields(annotations, projection, XtProjectionSite::Surface, &id)?;

        ir.geometry
            .surfaces
            .push(Surface::new(id.clone(), geometry));
        surfaces_by_xmt.insert(node.xmt(), id);
    }
    for (fi, surf) in nurbs_surfaces.iter().enumerate() {
        counts.nurbs_surfaces += 1;
        let id: SurfaceId = scope.id_from_display_kind(
            host.profiles.identity.kind(XtIdentityKind::NurbsSurface),
            host.profiles
                .identity
                .carrier_key(fi, graph.at_pos(surf.pos).map(Node::xmt)),
        )?;
        if *record_provenance {
            annotations.note(
                &id,
                source_stream,
                cadmpeg_core::decode::u64_from_index(surf.pos),
                Some(
                    host.profiles
                        .annotation
                        .label(XtAnnotationSite::NurbsSurface),
                ),
            );
        }
        write_fields(annotations, projection, XtProjectionSite::NurbsSurface, &id)?;

        ir.geometry
            .surfaces
            .push(Surface::new(id.clone(), surf.geometry.clone()));
        if let Some(node) = graph.at_pos(surf.pos) {
            surfaces_by_xmt.insert(node.xmt(), id);
        }
    }
    Ok(())
}

struct StreamEmitter<'a, 'h, 'p> {
    state: &'a mut DecodeState,
    pass: &'a StreamPass<'h, 'p>,
    carriers: &'a mut StreamCarriers,
    procedural_admission: &'a mut cadmpeg_ir::brep::procedural::ProceduralIndex,
}

impl StreamEmitter<'_, '_, '_> {
    fn resolve_stream_offsets(
        &mut self,
        saved: &BTreeMap<u32, (SurfaceId, f64)>,
        pending_offsets: &mut Vec<(usize, OffsetSurface)>,
    ) -> Result<(), CodecError> {
        let mut emitter = OffsetEmitter {
            ir: &mut self.state.ir,
            annotations: &mut self.state.annotations,
            surfaces_by_xmt: &mut self.carriers.surfaces_by_xmt,
            procedural_admission: self.procedural_admission,
            saved,
            counts: &mut self.state.counts,
            scope: &self.pass.scope,
            source_stream: &self.pass.source_stream,
            codec_format: self.pass.host.codec_format.clone(),
            profiles: self.pass.host.profiles,
            projection: self.pass.projection,
        };
        for (index, offset) in std::mem::take(pending_offsets) {
            if !emitter.try_emit(index, &offset)? {
                pending_offsets.push((index, offset));
            }
        }
        Ok(())
    }
}

/// The indices of `records`, each after the records that it names. A record on
/// a cycle, or that leads to one, comes last.
fn referenced_first<const N: usize>(
    records: impl ExactSizeIterator<Item = u32>,
    named: impl Fn(usize) -> [Option<u32>; N],
) -> Vec<usize> {
    let count = records.len();
    let indices: HashMap<u32, usize, cadmpeg_ir::identity_hash::FastBuildHasher> = records
        .enumerate()
        .map(|(index, xmt)| (xmt, index))
        .collect();
    let mut order = cadmpeg_core::graph::dependency_order(
        count,
        |index| {
            named(index)
                .into_iter()
                .flatten()
                .filter_map(|xmt| indices.get(&xmt).copied())
        },
        |index| index,
    );
    let ordered: BTreeSet<usize> = order.iter().copied().collect();
    order.extend((0..count).filter(|index| !ordered.contains(index)));
    order
}

impl StreamEmitter<'_, '_, '_> {
    fn emit_blend_surfaces(&mut self) -> Result<(), CodecError> {
        let DecodeState {
            ir,
            annotations,
            counts,
            native_facts,
            ..
        } = self.state;
        let si = self.pass.si;
        let host = self.pass.host;
        let projection = self.pass.projection;
        let view = self.pass.view;
        let scope = &self.pass.scope;
        let source_stream = &self.pass.source_stream;
        let StreamCarriers {
            surfaces_by_xmt,
            pending_blend_supports,
            pending_blend_spines,
            ..
        } = self.carriers;
        let procedural_admission = &mut *self.procedural_admission;
        let edge_canals: BTreeSet<u32> = view
            .blend_surfaces
            .iter()
            .filter(|blend| blend.state.is_edge_canal())
            .map(|blend| blend.xmt)
            .collect();
        for (bi, blend) in view.blend_surfaces.iter().copied().enumerate() {
            let rolls_on_edge = blend
                .state
                .support_xmts()
                .iter()
                .any(|support| edge_canals.contains(support));
            if blend.subtype == b'E' && !rolls_on_edge {
                native_facts.push(XtLoss::CarrierBlendSubtypeAssumed {
                    stream: si,
                    offset: blend.pos,
                    subtype: blend.subtype,
                });
            }
            let surface_id: SurfaceId = scope.id_from_display_kind(
                host.profiles.identity.kind(XtIdentityKind::BlendSurface),
                host.profiles.identity.carrier_key(bi, Some(blend.xmt)),
            )?;
            let procedural_id: ProceduralSurfaceId = scope.id_from_display_kind(
                host.profiles
                    .identity
                    .kind(XtIdentityKind::BlendConstruction),
                host.profiles.identity.carrier_key(bi, Some(blend.xmt)),
            )?;
            annotations.note(
                &surface_id,
                source_stream,
                cadmpeg_core::decode::u64_from_index(blend.pos),
                Some(
                    host.profiles
                        .annotation
                        .label(XtAnnotationSite::BlendSurface),
                ),
            );
            write_fields(
                annotations,
                projection,
                XtProjectionSite::BlendSurface,
                &surface_id,
            )?;

            ir.geometry.surfaces.push(Surface {
                source_object: Some(SourceObjectAssociation::new(
                    host.codec_format.clone(),
                    cadmpeg_core::text::NonBlankString::new(format!(
                        "{}:blend-surface-record#{}",
                        scope.prefix(),
                        blend.xmt
                    ))
                    .ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("source object_id must not be empty")
                    })?,
                )),
                ..Surface::new(
                    surface_id.clone(),
                    SurfaceGeometry::Procedural {
                        construction: procedural_id.clone(),
                        cache: None,
                    },
                )
            });
            annotations.note(
                &procedural_id,
                source_stream,
                cadmpeg_core::decode::u64_from_index(blend.pos),
                Some(
                    host.profiles
                        .annotation
                        .label(XtAnnotationSite::BlendSurface),
                ),
            );
            write_fields(
                annotations,
                projection,
                XtProjectionSite::BlendConstruction,
                &procedural_id,
            )?;
            let procedural_index = ir.geometry.procedural_surfaces.len();

            let attached = procedural_admission.add(
                &mut ir.geometry,
                &surface_id.clone(),
                ProceduralSurface::new(
                    procedural_id,
                    ProceduralSurfaceDefinition::Blend(
                        cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload::try_new(
                            [None, None],
                            None,
                            BlendRadiusLaw::Constant {
                                signed_radius: blend.state.first_offset(),
                            },
                            BlendCrossSection::Circular,
                            None,
                        )
                        .map_err(cadmpeg_core::CodecError::malformed)?,
                    ),
                    None,
                ),
            )?;
            if attached.is_ok() {
                pending_blend_supports.push((
                    procedural_index,
                    blend.state.support_xmts(),
                    blend.state.offsets(),
                ));
                if blend.state.spine_xmt() > 1 {
                    pending_blend_spines.push((procedural_index, blend.state.spine_xmt()));
                }
            }
            surfaces_by_xmt.insert(blend.xmt, surface_id);
            counts.blend_surfaces += 1;
        }
        Ok(())
    }
}

fn emit_curves(
    state: &mut DecodeState,
    pass: &StreamPass<'_, '_>,
    carriers: &mut StreamCarriers,
    nurbs_curves: &[crate::xt::carrier::nurbs::Curve],
    nurbs_pcurves: &[crate::xt::carrier::nurbs::Pcurve],
) -> Result<(), CodecError> {
    let DecodeState {
        ir,
        annotations,
        counts,
        native_facts,
        record_provenance,
        ..
    } = state;
    let si = pass.si;
    let host = pass.host;
    let projection = pass.projection;
    let view = pass.view;
    let graph = &view.graph;
    let scope = &pass.scope;
    let source_stream = &pass.source_stream;
    let StreamCarriers {
        curves_by_xmt,
        reversed_curves,
        pcurves_by_xmt,
        ..
    } = carriers;
    for (ci, (geometry, node)) in ordered_curve_candidates(graph).into_iter().enumerate() {
        match &geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Line(_)) => counts.lines += 1,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_)) => counts.circles += 1,
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_)) => counts.ellipses += 1,
            CurveGeometry::Solved(SolvedCurveGeometry::Parabola(_)) => {}
            CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(_)) => {}
            CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(_)) => {}
            CurveGeometry::Solved(SolvedCurveGeometry::Composite { .. }) => {}
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_)) => {}
            CurveGeometry::Procedural { .. } => {}
            CurveGeometry::Solved(SolvedCurveGeometry::Polyline(_)) => {}
            CurveGeometry::Solved(SolvedCurveGeometry::Transformed(_)) => {}
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. }) => {}
        }
        let id: CurveId = crate::xt::transfer::mint_carrier_id(
            scope,
            host.profiles.identity,
            XtIdentityKind::Curve,
            ci,
            Some(node.xmt()),
        )?;
        annotate_node(
            annotations,
            &id,
            source_stream,
            node,
            curve_tag(
                host.profiles.annotation,
                geometry.solved().ok_or_else(|| {
                    cadmpeg_core::CodecError::NotImplemented(
                        "carrier has no solved geometry".into(),
                    )
                })?,
            ),
        );
        write_fields(annotations, projection, XtProjectionSite::Curve, &id)?;

        ir.geometry.curves.push(Curve::new(id.clone(), geometry));
        curves_by_xmt.insert(node.xmt(), id);
    }
    for (ci, crv) in nurbs_curves.iter().enumerate() {
        counts.nurbs_curves += 1;
        let id: CurveId = crate::xt::transfer::mint_carrier_id(
            scope,
            host.profiles.identity,
            XtIdentityKind::NurbsCurve,
            ci,
            graph.at_pos(crv.pos).map(Node::xmt),
        )?;
        if *record_provenance {
            annotations.note(
                &id,
                source_stream,
                cadmpeg_core::decode::u64_from_index(crv.pos),
                Some(host.profiles.annotation.label(XtAnnotationSite::NurbsCurve)),
            );
        }
        write_fields(annotations, projection, XtProjectionSite::NurbsCurve, &id)?;

        ir.geometry
            .curves
            .push(Curve::new(id.clone(), crv.geometry.clone()));
        if let Some(node) = graph.at_pos(crv.pos) {
            curves_by_xmt.insert(node.xmt(), id);
        }
    }

    let polylines = view
        .primary
        .as_ref()
        .map(polyline::parse)
        .unwrap_or_default();
    for refusal in polylines.refusals {
        native_facts.push(XtLoss::CarrierPolylineNotTransferred {
            stream: si,
            offset: refusal.pos,
            cause: refusal.cause,
        });
    }
    if !polylines.curves.is_empty() {
        native_facts.push(XtLoss::CarrierPolylineParameterAssumed {
            stream: si,
            count: polylines.curves.len(),
        });
    }
    for curve in polylines.curves {
        let id: CurveId = scope.id_from_display_kind(
            host.profiles.identity.kind(XtIdentityKind::PolylineCurve),
            curve.xmt,
        )?;
        if *record_provenance {
            annotations.note(
                &id,
                source_stream,
                cadmpeg_core::decode::u64_from_index(curve.pos),
                Some(host.profiles.annotation.label(XtAnnotationSite::Polyline)),
            );
        }
        write_fields(
            annotations,
            projection,
            XtProjectionSite::PolylineCurve,
            &id,
        )?;
        let last = curve
            .geometry
            .point_count()
            .checked_sub(1)
            .and_then(|index| curve.geometry.parameter_at(index));
        let domain = curve
            .geometry
            .parameter_at(0)
            .zip(last)
            .and_then(|(first, last)| {
                cadmpeg_ir::scalar::IncreasingParameterInterval::new([first.get(), last.get()])
            });
        ir.geometry.curves.push(Curve {
            parameter_range: domain,
            ..Curve::new(
                id.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Polyline(curve.geometry)),
            )
        });
        if curve.reversed {
            reversed_curves.insert(curve.xmt);
        }
        curves_by_xmt.insert(curve.xmt, id);
        counts.polyline_curves += 1;
    }

    for (pi, pcurve) in nurbs_pcurves.iter().enumerate() {
        let id: PcurveId = scope.id_from_display_kind(
            host.profiles.identity.kind(XtIdentityKind::NurbsPcurve),
            host.profiles
                .identity
                .carrier_key(pi, graph.at_pos(pcurve.pos).map(Node::xmt)),
        )?;
        if *record_provenance {
            annotations.note(
                &id,
                source_stream,
                cadmpeg_core::decode::u64_from_index(pcurve.pos),
                Some(host.profiles.annotation.label(XtAnnotationSite::BCurve2d)),
            );
        }
        write_fields(annotations, projection, XtProjectionSite::Pcurve, &id)?;

        ir.geometry.pcurves.push(Pcurve {
            id: id.clone(),
            geometry: pcurve.geometry.clone(),
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
        });
        if let Some(node) = graph.at_pos(pcurve.pos) {
            pcurves_by_xmt.insert(node.xmt(), id);
        }
    }
    Ok(())
}

#[derive(Default)]
struct ClosedChartUses {
    trims: Vec<seam::TrimLimit>,
    /// The arcs of the edges that name the chart without a trimmed curve.
    arcs: Vec<[seam::ArcEnd; 2]>,
    /// Whether each such edge states an arc.
    arcs_resolve: bool,
}

/// Blend spines are left out: a blend surface takes the parameters of its spine.
fn closed_chart_uses(
    ir: &CadIr,
    view: &crate::xt::graph::StreamView<'_>,
    carriers: &StreamCarriers,
    curves: &[IntersectionCurve],
) -> BTreeMap<u32, ClosedChartUses> {
    let closed = curves
        .iter()
        .filter(|curve| seam::is_closed(curve))
        .map(|curve| curve.xmt)
        .filter(|xmt| {
            !carriers
                .pending_blend_spines
                .iter()
                .any(|(_, spine)| spine == xmt)
        })
        .collect::<BTreeSet<_>>();
    if closed.is_empty() {
        return BTreeMap::new();
    }
    let records = TopologyRecords::new(&ir.geometry);
    let mut arcs = seam::curve_arcs(&view.graph, &carriers.reversed_curves, &closed, |xmt| {
        let point = records.points(carriers.points_by_xmt.get(&xmt)?.as_str())?;
        Some(point.position().get())
    });
    let mut edges = BTreeMap::<u32, usize>::new();
    for edge in view.graph.of_kind(NodeKind::Edge) {
        if let Some(curve) = edge.edge_fields().and_then(|fields| fields.curve) {
            *edges.entry(u32::from(curve)).or_default() += 1;
        }
    }
    let mut uses = closed
        .into_iter()
        .map(|xmt| {
            let arcs = arcs.remove(&xmt).unwrap_or_default();
            let arcs_resolve = arcs.len() == edges.get(&xmt).copied().unwrap_or_default();
            let uses = ClosedChartUses {
                trims: Vec::new(),
                arcs,
                arcs_resolve,
            };
            (xmt, uses)
        })
        .collect::<BTreeMap<_, _>>();
    for trim in &view.trimmed_curves {
        let Some(uses) = uses.get_mut(&trim.state.basis()) else {
            continue;
        };
        let ends = trim.state.points().into_iter().zip(trim.state.parameters());
        uses.trims
            .extend(ends.map(|(point, parameter)| seam::TrimLimit {
                end: seam::ArcEnd {
                    position: Point3::from(point),
                    allowance: crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM,
                },
                parameter,
            }));
    }
    uses
}

fn scan_intersections(
    state: &mut DecodeState,
    pass: &StreamPass<'_, '_>,
    carriers: &StreamCarriers,
    budgets: &DecodeBudgets<'_>,
) -> Result<StreamIntersections, CodecError> {
    let DecodeState {
        ir,
        counts,
        native_facts,
        ..
    } = state;
    let si = pass.si;
    let view = pass.view;
    let StreamCarriers {
        surfaces_by_xmt, ..
    } = carriers;
    let DecodeBudgets {
        serialized_support_uv_geometry_budget,
        ..
    } = budgets;
    let intersection_scan = view.intersections.clone();
    counts
        .intersection_rejections
        .extend(intersection_scan.rejected);
    let intersection_constructions = intersection_scan.constructions;
    let chart_uses = closed_chart_uses(ir, pass.view, carriers, &intersection_scan.curves);
    let mut charted_intersections = BTreeMap::new();
    for mut curve in intersection_scan.curves {
        // A trimmed curve states its parameters, and the senses of an edge
        // without one are read as its arc.
        if let Some(uses) = chart_uses.get(&curve.xmt) {
            if !uses.trims.is_empty() {
                if let Some(moved) = uses
                    .arcs_resolve
                    .then(|| seam::move_seam_to_trims(&curve, &uses.trims, &uses.arcs))
                    .flatten()
                {
                    curve = moved;
                }
            } else if let Some(moved) = seam::move_seam(&curve, &uses.arcs) {
                curve = moved;
                native_facts.push(XtLoss::IntersectionSeamArcAssumed {
                    stream: si,
                    offset: curve.pos,
                });
            }
        }
        if curve.rows_after_chart {
            native_facts.push(XtLoss::IntersectionChartCountAssumed {
                stream: si,
                offset: curve.pos,
            });
        }
        if curve.terminator_extended.contains(&true) {
            native_facts.push(XtLoss::IntersectionTerminatorChordAssumed {
                stream: si,
                offset: curve.pos,
            });
        }
        if curve.limit_absent {
            native_facts.push(XtLoss::IntersectionLimitAbsent {
                stream: si,
                offset: curve.pos,
            });
        }
        charted_intersections.insert(curve.xmt, curve);
    }
    let mut uncharted_intersections = BTreeMap::new();
    for curve in intersection_scan.uncharted {
        uncharted_intersections.insert(curve.xmt, curve);
    }
    let intersection_support_uv = {
        type PendingSupportUvMemo = (
            crate::xt::emitted::replay_solves::CompactInputKey,
            (SupportUv, usize),
            cadmpeg_core::decode::DecodeTrace,
        );

        let solves = pass.host.hooks.replay_solves();
        let _digest_scope = crate::xt::emitted::replay_solves::SurfaceDigestScope::for_surfaces(
            &ir.geometry.surfaces,
        );
        let model_index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let eval_one = |construction: &crate::xt::topology::CompositeCurve,
                        geometry_budget: &GeometryWorkBudget<'_>|
         -> Result<
            Option<(u32, SupportUv, Option<PendingSupportUvMemo>)>,
            cadmpeg_core::CodecError,
        > {
            let Some((charted, fit_tolerance)) = charted_intersections
                .get(&construction.xmt)
                .and_then(|charted| Some((charted, charted.fit_tolerance?.get())))
            else {
                return Ok(None);
            };
            let memo_key = solves.and_then(|_| {
                support_uv_validation_memo_key(
                    &model_index,
                    surfaces_by_xmt,
                    charted,
                    fit_tolerance,
                    ir.tolerances.linear.get(),
                )
            });
            if let (Some(solves), Some(key)) = (solves, memo_key.as_ref()) {
                if let Some((cached_uv, work_used)) =
                    solves.lookup_intersection_support_uv(geometry_budget.ctx, key, |work_used| {
                        !geometry_budget.exhausted() && work_used <= geometry_budget.remaining()
                    })
                {
                    let charged = geometry_budget.charge_by(work_used);
                    debug_assert!(charged);
                    return Ok(Some((construction.xmt, cached_uv, None)));
                }
            }
            let eval_uncached = || -> Result<(SupportUv, bool), cadmpeg_core::CodecError> {
                let mut support_uv = validate_serialized_support_uv_with_index(
                    &model_index,
                    &crate::xt::carrier::support_uv::SerializedSupportUvFit {
                        surfaces_by_xmt,
                        supports: [Some(charted.primary_support), charted.secondary_support],
                        points: &charted.samples.points(),
                        fit_tolerance,
                        lanes: &charted.support_uv,
                    },
                    geometry_budget,
                )?;
                if let Some(ext_support_uv) = assign_ext11_support_uv_with_index(
                    &model_index,
                    &crate::xt::carrier::support_uv::SerializedSupportUvFit {
                        surfaces_by_xmt,
                        supports: [Some(charted.primary_support), charted.secondary_support],
                        points: &charted.samples.points(),
                        fit_tolerance,
                        lanes: &charted.ext_support_uv,
                    },
                    geometry_budget,
                )? {
                    for side in 0..2 {
                        if support_uv[side].is_none() {
                            support_uv[side] = ext_support_uv[side]
                                .as_ref()
                                .map(|lane| {
                                    SupportUvLane::from_checked(
                                        lane.as_slice().to_vec(),
                                        lane.as_slice().len(),
                                    )
                                    .ok_or_else(|| {
                                        CodecError::malformed("copied support-UV lane count")
                                    })
                                })
                                .transpose()?;
                        }
                    }
                }
                Ok((support_uv, geometry_budget.exhausted()))
            };
            let (support_uv, memo) = if let (Some(_), Some(key)) = (solves, memo_key) {
                let before = geometry_budget.consumed();
                let (result, trace) = geometry_budget.ctx.record_trace(eval_uncached);
                let (support_uv, exhausted) = result?;
                let memo = if exhausted {
                    None
                } else {
                    geometry_budget
                        .consumed()
                        .checked_sub(before)
                        .map(|work_used| (key, (support_uv.clone(), work_used), trace))
                };
                (support_uv, memo)
            } else {
                (eval_uncached()?.0, None)
            };
            Ok(Some((construction.xmt, support_uv, memo)))
        };
        let mut values = BTreeMap::new();
        let max_workers = cadmpeg_core::parallelism();
        let permit = max_workers
            .checked_sub(1)
            .filter(|&extra| extra > 0)
            .and_then(|extra| pass.host.hooks.fit_workers(extra));
        let workers = permit
            .as_ref()
            .map_or(max_workers, |permit| 1 + permit.count())
            .min(intersection_constructions.len());
        let start_serial = if workers > 1
            && intersection_constructions.len() >= 16
            && !serialized_support_uv_geometry_budget.exhausted()
        {
            let ctx = serialized_support_uv_geometry_budget.ctx;
            let remaining = serialized_support_uv_geometry_budget.remaining();
            let forks = ctx.fork_each(workers, &intersection_constructions, |fork_ctx, item| {
                let _worker_digest_scope =
                    crate::xt::emitted::replay_solves::SurfaceDigestScope::for_surfaces(
                        &ir.geometry.surfaces,
                    );
                let fork_budget = GeometryWorkBudget::from_context(fork_ctx, remaining);
                let result = eval_one(item, &fork_budget).ok()?;
                if fork_budget.exhausted()
                    || !fork_budget.take_blend_section_orders_assumed().is_empty()
                    || !fork_budget.take_blend_section_orders_read().is_empty()
                {
                    return None;
                }
                Some((result, fork_budget.consumed()))
            });
            let mut committed = 0usize;
            for fork in forks {
                let work_used = fork.value.1;
                if serialized_support_uv_geometry_budget.exhausted()
                    || work_used > serialized_support_uv_geometry_budget.remaining()
                    || !ctx.commit_fork(&fork)
                    || !serialized_support_uv_geometry_budget.charge_by(work_used)
                {
                    break;
                }
                if let Some((xmt, support_uv, memo)) = fork.value.0 {
                    if let (Some(solves), Some((key, result, trace))) = (solves, memo) {
                        solves.store_intersection_support_uv(ctx, key, result, trace);
                    }
                    values.insert(xmt, support_uv);
                }
                committed += 1;
            }
            committed
        } else {
            0
        };
        for construction in &intersection_constructions[start_serial..] {
            let budget = serialized_support_uv_geometry_budget;
            let slice = budget.isolated_slice(budget.remaining());
            let value = eval_one(construction, &slice)?;
            let touched_section_orders = budget.absorb_section_orders_assumed(&slice);
            let child_ok = budget.consume_child(&slice).is_ok();
            if child_ok && slice.exhausted() {
                budget.exhaust();
            }
            if let Some((xmt, support_uv, memo)) = value {
                if child_ok && !slice.exhausted() && !touched_section_orders {
                    if let (Some(solves), Some((key, result, trace))) = (solves, memo) {
                        solves.store_intersection_support_uv(budget.ctx, key, result, trace);
                    }
                }
                values.insert(xmt, support_uv);
            }
        }
        values
    };
    Ok(StreamIntersections {
        constructions: intersection_constructions,
        charted: charted_intersections,
        uncharted: uncharted_intersections,
        support_uv: intersection_support_uv,
    })
}

fn emit_intersections(
    state: &mut DecodeState,
    pass: &StreamPass<'_, '_>,
    carriers: &mut StreamCarriers,
    procedural_admission: &mut cadmpeg_ir::brep::procedural::ProceduralIndex,
    intersections: StreamIntersections,
) -> Result<(), CodecError> {
    let StreamIntersections {
        constructions: intersection_constructions,
        charted: charted_intersections,
        uncharted: uncharted_intersections,
        support_uv: intersection_support_uv,
    } = intersections;
    let DecodeState {
        ir,
        annotations,
        counts,
        ..
    } = state;
    let si = pass.si;
    let host = pass.host;
    let projection = pass.projection;
    let container_scope = pass.container_scope;
    let scope = &pass.scope;
    let source_stream = &pass.source_stream;
    let StreamCarriers {
        surfaces_by_xmt,
        curves_by_xmt,
        pending_ext11_support_uv,
        validated_support_uv_lanes,
        chart_fit_tolerances,
        pending_intersection_supports,
        point_charts,
        assumed_base_scale_charts,
        ..
    } = carriers;
    let surface_positions =
        first_surface_positions(&ir.geometry.surfaces, surfaces_by_xmt.values());
    let intersection_support_maps = SupportParameterMaps::default();
    for (ci, construction) in intersection_constructions.into_iter().enumerate() {
        let curve_id: CurveId = scope.id_from_display_kind(
            host.profiles
                .identity
                .kind(XtIdentityKind::IntersectionCurve),
            host.profiles
                .identity
                .carrier_key(ci, Some(construction.xmt)),
        )?;
        let procedural_id: ProceduralCurveId = scope.id_from_display_kind(
            host.profiles
                .identity
                .kind(XtIdentityKind::IntersectionConstruction),
            host.profiles
                .identity
                .carrier_key(ci, Some(construction.xmt)),
        )?;
        let unknown_id: UnknownId = container_scope.id_from_display_kind(
            host.profiles.identity.kind(XtIdentityKind::RetainedStream),
            si,
        )?;
        let charted = charted_intersections.get(&construction.xmt);
        let uncharted = if let Some(uncharted) = uncharted_intersections.get(&construction.xmt) {
            let [first, second] = uncharted
                .supports
                .references()
                .map(|xmt| surfaces_by_xmt.get(&u32::from(xmt)));
            if let [Some(first), Some(second)] = [first, second] {
                cadmpeg_ir::geometry::intersection_curves::TolerantIntersectionConstruction::from_parts(
                    [first.clone(), second.clone()],
                    uncharted.endpoints,
                    uncharted.tolerance.into(),
                )
                .ok()
            } else {
                None
            }
        } else {
            None
        };
        if let Some(charted) = charted {
            if charted.base_scale_assumed {
                assumed_base_scale_charts.insert(curve_id.clone());
            }
            if let Some(chart) = &charted.point_chart {
                point_charts.push(StreamPointChart {
                    curve: curve_id.clone(),
                    construction: procedural_id.clone(),
                    supports: [Some(charted.primary_support), charted.secondary_support],
                    chart: chart.clone(),
                });
            }
            if let Some(support_uv) = intersection_support_uv.get(&construction.xmt) {
                for (side, lane) in support_uv.iter().enumerate() {
                    if lane.is_some() {
                        validated_support_uv_lanes.insert((procedural_id.clone(), side));
                    }
                }
            }
            let [value_first, value_second] = [0, 1].map(|side| {
                charted.support_uv[side]
                    .as_ref()
                    .map(|lane| {
                        SupportUvLane::from_checked(lane.as_slice().to_vec(), lane.as_slice().len())
                            .ok_or_else(|| CodecError::malformed("copied support-UV lane count"))
                    })
                    .transpose()
            });
            let [ext_first, ext_second] = [0, 1].map(|side| {
                charted.ext_support_uv[side]
                    .as_ref()
                    .map(|lane| {
                        SupportUvLane::from_checked(lane.as_slice().to_vec(), lane.as_slice().len())
                            .ok_or_else(|| CodecError::malformed("copied support-UV lane count"))
                    })
                    .transpose()
            });

            let serialized = SerializedSupportUv {
                values: [value_first?, value_second?],
                ext11: [ext_first?, ext_second?],
            };
            let fit_tolerance = charted
                .fit_tolerance
                .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get);
            chart_fit_tolerances.insert(curve_id.clone(), fit_tolerance.unwrap_or(0.0));
            if let Some(fit_tolerance) = fit_tolerance {
                pending_ext11_support_uv.push((
                    procedural_id.clone(),
                    charted.samples.clone(),
                    fit_tolerance,
                    serialized,
                ));
            }
        }
        annotations.note(
            &curve_id,
            source_stream,
            cadmpeg_core::decode::u64_from_index(construction.pos),
            Some(
                host.profiles
                    .annotation
                    .label(XtAnnotationSite::Intersection),
            ),
        );
        if charted.is_some() || uncharted.is_some() {
            write_fields(
                annotations,
                projection,
                XtProjectionSite::IntersectionCurve,
                &curve_id,
            )?;
        } else {
            annotations.exactness(
                &curve_id,
                exactness_for(
                    projection,
                    XtProjectionSite::IntersectionCurve,
                    crate::xt::policy::XtExactness::Unknown,
                )
                .into_ir(),
            );
        }

        ir.geometry.curves.push(Curve {
            source_object: Some(SourceObjectAssociation::new(
                host.codec_format.clone(),
                cadmpeg_core::text::NonBlankString::new(format!(
                    "{}:intersection-record#{}",
                    scope.prefix(),
                    construction.xmt
                ))
                .ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("source object_id must not be empty")
                })?,
            )),
            ..Curve::new(
                curve_id.clone(),
                if let Some(charted) = charted {
                    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                        cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
                            1,
                            cadmpeg_ir::geometry::nurbs::linear_knots(charted.samples.parameters()),
                            charted.samples.points(),
                            None,
                            false,
                        )
                        .map_err(|error| CodecError::Malformed(error.to_string()))?,
                    ))
                } else if uncharted.is_some() {
                    CurveGeometry::Procedural {
                        construction: procedural_id.clone(),
                        cache: None,
                    }
                } else {
                    CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                        record: Some(unknown_id.clone()),
                    })
                },
            )
        });
        annotations.note(
            &procedural_id,
            source_stream,
            cadmpeg_core::decode::u64_from_index(construction.pos),
            Some(
                host.profiles
                    .annotation
                    .label(XtAnnotationSite::Intersection),
            ),
        );
        if charted.is_some() || uncharted.is_some() {
            write_fields(
                annotations,
                projection,
                XtProjectionSite::IntersectionConstruction,
                &procedural_id,
            )?;
        } else {
            annotations.exactness(
                &procedural_id,
                exactness_for(
                    projection,
                    XtProjectionSite::IntersectionConstruction,
                    crate::xt::policy::XtExactness::Unknown,
                )
                .into_ir(),
            );
        }
        let definition = if let Some(charted) = charted {
            let support_uv = if let Some(lanes) = intersection_support_uv.get(&construction.xmt) {
                let [first, second] = [0, 1].map(|side| {
                    lanes[side]
                        .as_ref()
                        .map(|lane| {
                            SupportUvLane::from_checked(
                                lane.as_slice().to_vec(),
                                lane.as_slice().len(),
                            )
                            .ok_or_else(|| CodecError::malformed("copied support-UV lane count"))
                        })
                        .transpose()
                });
                [first?, second?]
            } else {
                [None, None]
            };
            let parameters = charted.samples.parameters();
            let support = |xmt: Option<crate::xmt::NonNullXmt>| {
                xmt.and_then(|xmt| surfaces_by_xmt.get(&u32::from(xmt)))
                    .map(|id| {
                        let geometry = surface_positions
                            .get(id.as_str())
                            .and_then(|&position| ir.geometry.surfaces.get(position))
                            .map(|surface| &surface.geometry);
                        (id, geometry)
                    })
            };
            for (side, xmt) in [Some(charted.primary_support), charted.secondary_support]
                .into_iter()
                .enumerate()
            {
                if let Some(xmt) = xmt.filter(|_| support(xmt).is_none()) {
                    pending_intersection_supports.push((
                        procedural_id.clone(),
                        side,
                        u32::from(xmt),
                    ));
                }
            }
            let side_support = |xmt: Option<crate::xmt::NonNullXmt>| {
                support(xmt).map(|(id, geometry)| {
                    (
                        id,
                        geometry.map(|geometry| {
                            (
                                intersection_support_maps
                                    .get(ir, geometry)
                                    .unwrap_or(SupportParameterMap::IDENTITY),
                                intersection_support_maps.periods(ir, geometry),
                            )
                        }),
                    )
                })
            };
            let first = intersection_side(
                side_support(Some(charted.primary_support)),
                support_uv[0]
                    .as_deref()
                    .map(|uv| (uv, parameters.as_slice())),
            )?;
            let second = intersection_side(
                side_support(charted.secondary_support),
                support_uv[1]
                    .as_deref()
                    .map(|uv| (uv, parameters.as_slice())),
            )?;
            ProceduralCurveDefinition::Intersection {
                context: IntcurveSupportContext::without_discontinuities(
                    [first, second],
                    charted.samples.parameter_range(),
                )
                .map_err(cadmpeg_core::CodecError::malformed)?,
                asm: None,
                cache: None,
            }
        } else if let Some(construction) = uncharted {
            ProceduralCurveDefinition::TolerantIntersection {
                construction,
                parameterization: None,
                cache: None,
            }
        } else {
            ProceduralCurveDefinition::Unknown {
                native_kind: Some(format!("{}:intersection", host.profiles.identity.format())),
                record: Some(unknown_id),
                cache: None,
            }
        };
        let mut definition = definition;
        if let Some(fit_tolerance) = charted.and_then(|charted| charted.fit_tolerance) {
            definition
                .set_legacy_cache(cadmpeg_ir::geometry::legacy_cache::LegacyCache::new(
                    fit_tolerance,
                ))
                .map_err(cadmpeg_core::CodecError::malformed)?;
        }
        let procedural = ProceduralCurve::new(procedural_id, definition);

        let _attached =
            procedural_admission.add(&mut ir.geometry, &curve_id.clone(), procedural)?;

        curves_by_xmt.insert(construction.xmt, curve_id);
        counts.intersection_curves += 1;
    }
    Ok(())
}

/// Give each chart that stores points alone the native parameters that the
/// tangents of its supports state (`parasolid.md` §6.3). A chart without such
/// a tangent at one of its inner points keeps the chord parameters whole.
fn set_point_chart_parameters(
    state: &mut DecodeState,
    pass: &StreamPass<'_, '_>,
    carriers: &mut StreamCarriers,
    budgets: &DecodeBudgets<'_>,
) -> Result<(), CodecError> {
    let trimmed = pass
        .view
        .trimmed_curves
        .iter()
        .filter_map(|trim| carriers.curves_by_xmt.get(&trim.state.basis()));
    // Only a trimmed curve and a blend spine read a chart parameter.
    let read = trimmed
        .chain(
            state
                .ir
                .geometry
                .procedural_surfaces
                .iter()
                .filter_map(|surface| match surface.definition() {
                    ProceduralSurfaceDefinition::Blend(blend) => blend.spine().as_ref(),
                    _ => None,
                }),
        )
        .cloned()
        .collect::<BTreeSet<_>>();
    let charts = in_search_order(std::mem::take(&mut carriers.point_charts), &read);
    let mut stated = Vec::new();
    let mut kept = Vec::new();
    let mut unsearched = 0;
    if !charts.is_empty() {
        let _digest_scope = crate::xt::emitted::replay_solves::SurfaceDigestScope::for_surfaces(
            &state.ir.geometry.surfaces,
        );
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&state.ir);
        let solves = pass.host.hooks.replay_solves();
        let budget = &budgets.point_chart_geometry_budget;
        let max_workers = cadmpeg_core::parallelism();
        let permit = max_workers
            .checked_sub(1)
            .filter(|&extra| extra > 0)
            .and_then(|extra| pass.host.hooks.fit_workers(extra));
        let workers = permit
            .as_ref()
            .map_or(max_workers, |permit| 1 + permit.count())
            .min(charts.len());
        let solved = solve_shared_chart_batch(
            solves,
            &index,
            &state.ir.geometry.surfaces,
            &charts,
            |stream_chart| {
                let supports = stream_chart.supports.map(|support| {
                    support.and_then(|xmt| carriers.surfaces_by_xmt.get(&u32::from(xmt)))
                });
                match supports {
                    [Some(first), Some(second)] => Some(([first, second], &stream_chart.chart)),
                    _ => None,
                }
            },
            budget,
            workers,
        )?;
        drop(permit);
        for (stream_chart, solved_item) in charts.into_iter().zip(solved) {
            match solved_item.parameters {
                Some(parameters) => stated.push((stream_chart, parameters)),
                None => {
                    if stream_chart.chart.is_turned() {
                        carriers
                            .turned_chord_charts
                            .insert(stream_chart.curve.clone());
                    }
                    if solved_item.exhausted && read.contains(&stream_chart.curve) {
                        unsearched += 1;
                    }
                    kept.push(stream_chart.curve);
                }
            }
        }
    }
    kept.extend(restate_charts(&mut state.ir, carriers, stated));
    let mut read_assumed: BTreeSet<&CurveId> =
        kept.iter().filter(|curve| read.contains(*curve)).collect();
    read_assumed.extend(
        carriers
            .assumed_base_scale_charts
            .iter()
            .filter(|curve| read.contains(*curve)),
    );
    if !read_assumed.is_empty() {
        state.native_facts.push(XtLoss::ChartParametersAssumed {
            stream: pass.si,
            count: read_assumed.len(),
            unsearched,
        });
    }
    Ok(())
}

/// The charts of `charts` whose scale changes, those that `read` holds first:
/// the charts share one work limit, and the parameters of the others are read
/// by nothing. Two points state one chord, whose scale is the stored one.
fn in_search_order(
    mut charts: Vec<StreamPointChart>,
    read: &BTreeSet<CurveId>,
) -> Vec<StreamPointChart> {
    charts.retain(|stated| stated.chart.inner_points().next().is_some());
    charts.sort_by_key(|stated| !read.contains(&stated.curve));
    charts
}

/// Write the native parameters of each chart of `stated` to all that reads
/// them: its curve, its construction and its pending support rows. Returns
/// the charts that keep their chord parameters.
fn restate_charts(
    ir: &mut CadIr,
    carriers: &mut StreamCarriers,
    stated: Vec<(StreamPointChart, std::sync::Arc<[f64]>)>,
) -> Vec<CurveId> {
    let geometry = &mut ir.geometry;
    let curves: HashMap<CurveId, usize, cadmpeg_ir::identity_hash::FastBuildHasher> = geometry
        .curves
        .iter()
        .enumerate()
        .map(|(index, curve)| (curve.id.clone(), index))
        .collect();
    let constructions: HashMap<
        ProceduralCurveId,
        usize,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    > = geometry
        .procedural_curves
        .iter()
        .enumerate()
        .map(|(index, procedural)| (procedural.id.clone(), index))
        .collect();
    let mut pending: HashMap<&ProceduralCurveId, &mut ChartSamples> = carriers
        .pending_ext11_support_uv
        .iter_mut()
        .map(|(construction, samples, ..)| (&*construction, samples))
        .collect();
    let mut kept = Vec::new();
    for (chart, parameters) in stated {
        let curve = curves
            .get(&chart.curve)
            .and_then(|&index| geometry.curves.get_mut(index));
        let construction = constructions
            .get(&chart.construction)
            .and_then(|&index| geometry.procedural_curves.get_mut(index));
        let samples = pending
            .get_mut(&chart.construction)
            .map(|samples| &mut **samples);
        if restate_chart(curve, construction, samples, &parameters).is_none() {
            kept.push(chart.curve);
        }
    }
    kept
}

/// Write `parameters` to the solved chart of `curve`, to the context of
/// `construction` and to `samples`. `None`, with all three as they were, when
/// one of them cannot take the parameters.
fn restate_chart(
    curve: Option<&mut Curve>,
    construction: Option<&mut ProceduralCurve>,
    samples: Option<&mut ChartSamples>,
    parameters: &[f64],
) -> Option<()> {
    let knots = cadmpeg_ir::geometry::nurbs::linear_knots(parameters.iter().copied());
    let solved = match &mut curve?.geometry {
        CurveGeometry::Solved(solved)
        | CurveGeometry::Procedural {
            cache: Some(solved),
            ..
        } => solved,
        CurveGeometry::Procedural { cache: None, .. } => return None,
    };
    let SolvedCurveGeometry::Nurbs(nurbs) = solved else {
        return None;
    };
    let context = construction?.intersection_context_mut()?;
    let restated_nurbs = nurbs.clone().with_knots(knots.clone()).ok()?;
    let restated_context = reknotted_context(context, &knots)?;
    if let Some(samples) = samples {
        *samples = samples.with_parameters(parameters)?;
    }
    *nurbs = restated_nurbs;
    *context = restated_context;
    Some(())
}

/// `context` with `knots` as the knots of its degree-1 support pcurves and
/// their ends as its interval. `None` when a pcurve is not such a chart lane.
fn reknotted_context(
    context: &IntcurveSupportContext,
    knots: &[f64],
) -> Option<IntcurveSupportContext> {
    let mut sides = context.sides().clone();
    for side in &mut sides {
        let Some(pcurve) = &mut side.pcurve else {
            continue;
        };
        let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
            return None;
        };
        if nurbs.degree() != 1 || nurbs.periodic() || nurbs.knots().len() != knots.len() {
            return None;
        }
        let lane = PcurveNurbs::new(1, knots.to_vec(), nurbs.pole_rows().clone(), false).ok()?;
        pcurve.geometry = PcurveGeometry::Nurbs { nurbs: lane };
    }
    IntcurveSupportContext::without_discontinuities(sides, [*knots.first()?, *knots.last()?]).ok()
}

fn bind_blend_spines(state: &mut DecodeState, carriers: &mut StreamCarriers) {
    let DecodeState { ir, .. } = state;
    let StreamCarriers {
        curves_by_xmt,
        pending_blend_spines,
        ..
    } = carriers;
    for (procedural_index, spine_xmt) in std::mem::take(pending_blend_spines) {
        let Some(spine_ref) = curves_by_xmt.get(&spine_xmt) else {
            continue;
        };
        let spine = spine_ref.clone();
        let Some(procedural) = ir.geometry.procedural_surfaces.get_mut(procedural_index) else {
            continue;
        };
        procedural.edit_definition(|definition| {
            if let ProceduralSurfaceDefinition::Blend(definition_payload) = definition {
                definition_payload.set_spine(Some(spine));
            }
        });
    }
}

/// The swept surfaces whose stated scale is the least curvature radius of their
/// section.
fn section_radius_scales(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    swept_surfaces: &[SweptSurface],
    curves_by_xmt: &BTreeMap<u32, CurveId>,
) -> Result<BTreeSet<u32>, CodecError> {
    let mut scales = BTreeMap::<&CurveId, Vec<(u32, f64)>>::new();
    for swept in swept_surfaces {
        if let Some((section, scale)) = curves_by_xmt.get(&swept.section).zip(swept.scale) {
            scales.entry(section).or_default().push((swept.xmt, scale));
        }
    }
    let mut out = BTreeSet::new();
    if scales.is_empty() {
        return Ok(out);
    }
    for curve in &ir.geometry.curves {
        let (Some(scales), Some(section)) = (scales.get(&curve.id), curve.geometry.solved()) else {
            continue;
        };
        for &(xmt, scale) in scales {
            if scale_is_section_radius(EvaluationAdmission::Decode(ctx), section, scale)? {
                out.insert(xmt);
            }
        }
    }
    Ok(out)
}

/// States `range` as the bounds of the curve `profile`: on that curve, or
/// where `copy` names one, on a copy of it, which other carriers do not see.
fn bound_spun_profile(
    ir: &mut CadIr,
    profile: &CurveId,
    copy: Option<&CurveId>,
    range: [f64; 2],
) -> Result<(), CodecError> {
    let curve = ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| &curve.id == profile)
        .ok_or_else(|| CodecError::malformed("SPUN_SURF profile is absent"))?;
    let scale = if matches!(curve.geometry.solved(), Some(SolvedCurveGeometry::Line(_))) {
        crate::precision::MM_PER_METRE
    } else {
        1.0
    };
    let mut range = range.map(|value| value * scale);
    range.sort_by(f64::total_cmp);
    let bounds = cadmpeg_ir::scalar::IncreasingParameterInterval::new(range)
        .ok_or_else(|| CodecError::malformed("SPUN_SURF profile bounds are not increasing"))?;
    if let Some(id) = copy {
        let bounded = cadmpeg_ir::geometry::Curve {
            id: id.clone(),
            parameter_range: Some(bounds),
            ..curve.clone()
        };
        ir.geometry.curves.push(bounded);
    } else {
        curve.parameter_range = Some(bounds);
    }
    Ok(())
}

impl StreamEmitter<'_, '_, '_> {
    fn emit_swept_and_spun_surfaces(&mut self, ctx: &DecodeContext<'_>) -> Result<(), CodecError> {
        let DecodeState {
            ir,
            annotations,
            counts,
            native_facts,
            ..
        } = self.state;
        let si = self.pass.si;
        let host = self.pass.host;
        let projection = self.pass.projection;
        let view = self.pass.view;
        let scope = &self.pass.scope;
        let source_stream = &self.pass.source_stream;
        let StreamCarriers {
            surfaces_by_xmt,
            curves_by_xmt,
            ..
        } = self.carriers;
        let procedural_admission = &mut *self.procedural_admission;
        let section_radius_scales =
            section_radius_scales(ctx, ir, &view.swept_surfaces, curves_by_xmt)?;
        for (wi, swept) in view.swept_surfaces.iter().enumerate() {
            if surfaces_by_xmt.contains_key(&swept.xmt) {
                continue;
            }
            let Some(profile) = curves_by_xmt.get(&swept.section).cloned() else {
                continue;
            };
            let surface_id: SurfaceId = scope.id_from_display_kind(
                host.profiles.identity.kind(XtIdentityKind::SweptSurface),
                host.profiles.identity.carrier_key(wi, Some(swept.xmt)),
            )?;
            let procedural_id: ProceduralSurfaceId = scope.id_from_display_kind(
                host.profiles
                    .identity
                    .kind(XtIdentityKind::SweptConstruction),
                host.profiles.identity.carrier_key(wi, Some(swept.xmt)),
            )?;
            annotations.note(
                &surface_id,
                source_stream,
                cadmpeg_core::decode::u64_from_index(swept.pos),
                Some(
                    host.profiles
                        .annotation
                        .label(XtAnnotationSite::SweptSurface),
                ),
            );
            write_fields(
                annotations,
                projection,
                XtProjectionSite::SweptSurface,
                &surface_id,
            )?;
            ir.geometry.surfaces.push(Surface {
                source_object: Some(SourceObjectAssociation::new(
                    host.codec_format.clone(),
                    cadmpeg_core::text::NonBlankString::new(format!(
                        "{}:swept-surface-record#{}",
                        scope.prefix(),
                        swept.xmt
                    ))
                    .ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("source object_id must not be empty")
                    })?,
                )),
                ..Surface::new(
                    surface_id.clone(),
                    SurfaceGeometry::Procedural {
                        construction: procedural_id.clone(),
                        cache: None,
                    },
                )
            });
            annotations.note(
                &procedural_id,
                source_stream,
                cadmpeg_core::decode::u64_from_index(swept.pos),
                Some(
                    host.profiles
                        .annotation
                        .label(XtAnnotationSite::SweptSurface),
                ),
            );
            write_fields(
                annotations,
                projection,
                XtProjectionSite::SweptConstruction,
                &procedural_id,
            )?;
            let construction =
                cadmpeg_ir::geometry::surface_payloads::LinearSweepSurfaceConstruction::try_new(
                    profile,
                    *swept.direction.as_raw(),
                )
                .map_err(cadmpeg_core::CodecError::malformed)?;
            let _attached = procedural_admission.add(
                &mut ir.geometry,
                &surface_id.clone(),
                ProceduralSurface::new(
                    procedural_id,
                    ProceduralSurfaceDefinition::LinearSweep(construction),
                    None,
                ),
            )?;
            if swept.scale.is_some() && !section_radius_scales.contains(&swept.xmt) {
                native_facts.push(XtLoss::CarrierSweptScaleAssumed {
                    stream: si,
                    offset: swept.pos,
                });
            }
            surfaces_by_xmt.insert(swept.xmt, surface_id);
            counts.swept_surfaces += 1;
        }
        // The profiles whose bounds are not of one spun surface alone: a carrier
        // without those bounds uses the curve, or an earlier spun surface set its own.
        let mut shared_profiles: BTreeSet<CurveId> = view
            .graph
            .carried_curve_xmts()
            .into_iter()
            .chain(view.swept_surfaces.iter().map(|swept| swept.section))
            .chain(
                view.spun_surfaces
                    .iter()
                    .filter(|spun| spun.profile_range.is_none())
                    .map(|spun| spun.profile),
            )
            .filter_map(|xmt| curves_by_xmt.get(&xmt).cloned())
            .collect();
        for (ri, spun) in view.spun_surfaces.iter().enumerate() {
            if surfaces_by_xmt.contains_key(&spun.xmt) {
                continue;
            }
            let Some(profile) = curves_by_xmt.get(&spun.profile).cloned() else {
                continue;
            };
            let profile = if let Some(range) = spun
                .profile_range
                .filter(|_| shared_profiles.contains(&profile))
            {
                let bounded_id: CurveId = scope.id_from_display_kind(
                    host.profiles.identity.kind(XtIdentityKind::SpunSurface),
                    format!(
                        "{}-profile",
                        host.profiles.identity.carrier_key(ri, Some(spun.xmt))
                    ),
                )?;
                bound_spun_profile(ir, &profile, Some(&bounded_id), range)?;
                annotations.note(
                    &bounded_id,
                    source_stream,
                    cadmpeg_core::decode::u64_from_index(spun.pos),
                    Some(
                        host.profiles
                            .annotation
                            .label(XtAnnotationSite::SpunSurface),
                    ),
                );
                write_fields(
                    annotations,
                    projection,
                    XtProjectionSite::Curve,
                    &bounded_id,
                )?;
                bounded_id
            } else {
                if let Some(range) = spun.profile_range {
                    bound_spun_profile(ir, &profile, None, range)?;
                    shared_profiles.insert(profile.clone());
                }
                profile
            };
            let axis = spun.axis.as_raw();
            let construction = spun_construction(profile, spun.base, [axis.x, axis.y, axis.z])
                .ok_or_else(|| CodecError::malformed("SPUN_SURF states no axis of revolution"))?;
            let surface_id: SurfaceId = scope.id_from_display_kind(
                host.profiles.identity.kind(XtIdentityKind::SpunSurface),
                host.profiles.identity.carrier_key(ri, Some(spun.xmt)),
            )?;
            let procedural_id: ProceduralSurfaceId = scope.id_from_display_kind(
                host.profiles
                    .identity
                    .kind(XtIdentityKind::SpunConstruction),
                host.profiles.identity.carrier_key(ri, Some(spun.xmt)),
            )?;
            annotations.note(
                &surface_id,
                source_stream,
                cadmpeg_core::decode::u64_from_index(spun.pos),
                Some(
                    host.profiles
                        .annotation
                        .label(XtAnnotationSite::SpunSurface),
                ),
            );
            write_fields(
                annotations,
                projection,
                XtProjectionSite::SpunSurface,
                &surface_id,
            )?;
            ir.geometry.surfaces.push(Surface {
                source_object: Some(SourceObjectAssociation::new(
                    host.codec_format.clone(),
                    cadmpeg_core::text::NonBlankString::new(format!(
                        "{}:spun-surface-record#{}",
                        scope.prefix(),
                        spun.xmt
                    ))
                    .ok_or_else(|| CodecError::malformed("source object_id must not be empty"))?,
                )),
                ..Surface::new(
                    surface_id.clone(),
                    SurfaceGeometry::Procedural {
                        construction: procedural_id.clone(),
                        cache: None,
                    },
                )
            });
            annotations.note(
                &procedural_id,
                source_stream,
                cadmpeg_core::decode::u64_from_index(spun.pos),
                Some(
                    host.profiles
                        .annotation
                        .label(XtAnnotationSite::SpunSurface),
                ),
            );
            write_fields(
                annotations,
                projection,
                XtProjectionSite::SpunConstruction,
                &procedural_id,
            )?;
            let _attached = procedural_admission.add(
                &mut ir.geometry,
                &surface_id.clone(),
                ProceduralSurface::new(
                    procedural_id,
                    ProceduralSurfaceDefinition::AxisRevolution(construction),
                    None,
                ),
            )?;
            if let Some(fact) = spun_frame_assumption(spun, si) {
                native_facts.push(fact);
            }
            surfaces_by_xmt.insert(spun.xmt, surface_id);
            counts.spun_surfaces += 1;
        }
        Ok(())
    }
}

fn emit_meshes(
    state: &mut DecodeState,
    pass: &StreamPass<'_, '_>,
    carriers: &mut StreamCarriers,
) -> Result<Vec<mesh::ShadedMesh>, CodecError> {
    let DecodeState {
        ir,
        annotations,
        counts,
        native_facts,
        ..
    } = state;
    let si = pass.si;
    let ordinal = pass.ordinal;
    let host = pass.host;
    let projection = pass.projection;
    let stream = pass.stream;
    let view = pass.view;
    let graph = &view.graph;
    let scope = &pass.scope;
    let source_stream = &pass.source_stream;
    let StreamCarriers {
        surfaces_by_xmt, ..
    } = carriers;
    let meshes = view
        .primary
        .as_ref()
        .map(|records| mesh::parse(records, stream.mesh_file))
        .unwrap_or_default();
    for refusal in meshes.refusals {
        native_facts.push(XtLoss::CarrierMeshNotTransferred {
            stream: si,
            offset: refusal.pos,
            cause: refusal.cause,
        });
    }
    let mut shaded_meshes = Vec::new();
    for (mi, mesh) in meshes.surfaces.into_iter().enumerate() {
        if mesh.received {
            native_facts.push(XtLoss::CarrierMeshReceiveAssumed {
                stream: si,
                offset: mesh.pos,
            });
        }
        let id: SurfaceId = scope.id_from_display_kind(
            host.profiles.identity.kind(XtIdentityKind::MeshSurface),
            host.profiles
                .identity
                .carrier_key(mi, graph.at_pos(mesh.pos).map(Node::xmt)),
        )?;
        annotations.note(
            &id,
            source_stream,
            cadmpeg_core::decode::u64_from_index(mesh.pos),
            Some(host.profiles.annotation.label(XtAnnotationSite::Mesh)),
        );
        write_fields(annotations, projection, XtProjectionSite::MeshSurface, &id)?;
        if let Some(normals) = mesh.normals {
            shaded_meshes.push(mesh::ShadedMesh {
                surface: id.clone(),
                id: scope.id_from_display_kind(
                    host.profiles
                        .identity
                        .kind(XtIdentityKind::MeshTessellation),
                    host.profiles
                        .identity
                        .carrier_key(mi, graph.at_pos(mesh.pos).map(Node::xmt)),
                )?,
                vertices: mesh.vertices.clone(),
                triangles: mesh.triangles.clone(),
                normals,
            });
        }
        let polygonal = cadmpeg_ir::geometry::sampled::PolygonalSurface::new(
            mesh.vertices.iter().map(|vertex| vertex.get()).collect(),
            mesh.triangles,
            mesh::SOURCE_CHORDAL_DEFLECTION,
        )
        .map_err(|error| {
            CodecError::malformed(format!(
                "parasolid#{ordinal} MESH at byte {} has no polygonal surface: {error}",
                mesh.pos
            ))
        })?;
        ir.geometry.surfaces.push(Surface::new(
            id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(polygonal)),
        ));
        surfaces_by_xmt.insert(mesh.xmt, id);
        counts.mesh_surfaces += 1;
    }
    Ok(shaded_meshes)
}

fn settle_stream_carriers(
    ctx: &DecodeContext<'_>,
    state: &mut DecodeState,
    pass: &StreamPass<'_, '_>,
    carriers: &mut StreamCarriers,
    intersection_index: &mut IntersectionIncidenceIndex,
) -> Result<(), CodecError> {
    let DecodeState {
        ir,
        annotations,
        native_facts,
        bounded_trims,
        ..
    } = state;
    let si = pass.si;
    let ordinal = pass.ordinal;
    let host = pass.host;
    let projection = pass.projection;
    let projection_host = pass.projection_host;
    let view = pass.view;
    let graph = &view.graph;
    let scope = &pass.scope;
    let source_stream = &pass.source_stream;
    let StreamCarriers {
        surfaces_by_xmt,
        curves_by_xmt,
        pcurves_by_xmt,
        pcurve_supports_by_xmt,
        trim_ranges,
        extended_pcurve_domains,
        pending_blend_supports,
        chart_fit_tolerances,
        pending_intersection_supports,
        invalid_pcurves,
        turned_chord_charts,
        ..
    } = carriers;
    if !invalid_pcurves.is_empty() {
        ir.geometry
            .pcurves
            .retain(|candidate| !invalid_pcurves.contains(&candidate.id));
        intersection_index.reindex_pcurves_after_prune(ir);
        native_facts.push(XtLoss::SurfaceCurveParametersUnconverted {
            stream: si,
            count: invalid_pcurves.len(),
        });
    }
    move_trims_into_pcurve_domains(
        ctx,
        ir,
        view,
        pcurves_by_xmt,
        pcurve_supports_by_xmt,
        trim_ranges,
    )?;
    let (extended_pcurves, original_domains) =
        extend_linear_pcurve_domains(ir, pcurves_by_xmt, trim_ranges)?;
    *extended_pcurve_domains = original_domains;
    if extended_pcurves > 0 {
        native_facts.push(XtLoss::PcurveDomainExtended {
            stream: si,
            count: extended_pcurves,
        });
    }
    let mint =
        |xmt| scope.id_from_display_kind(host.profiles.identity.kind(XtIdentityKind::Curve), xmt);
    let bounded_charts = bound_chart_trims(
        ir,
        view,
        curves_by_xmt,
        trim_ranges,
        turned_chord_charts,
        mint,
    )?;
    if !bounded_charts.is_empty() {
        native_facts.push(XtLoss::ChartTrimBounded {
            stream: si,
            count: bounded_charts.len(),
        });
    }
    for (curve_id, construction, fit_tolerance, pos) in bounded_charts {
        bounded_trims.push((curve_id.clone(), construction, fit_tolerance));
        annotations.note(
            &curve_id,
            source_stream,
            cadmpeg_core::decode::u64_from_index(pos),
            Some(
                host.profiles
                    .annotation
                    .label(XtAnnotationSite::Intersection),
            ),
        );
        write_fields(
            annotations,
            projection,
            XtProjectionSite::IntersectionCurve,
            &curve_id,
        )?;
        chart_fit_tolerances.insert(curve_id, fit_tolerance);
    }
    retain_unresolved_topology_carriers(
        ir,
        UnresolvedTopologyStream {
            stream_index: ordinal,
            graph,
            surfaces: surfaces_by_xmt,
            curves: curves_by_xmt,
            pcurves: pcurves_by_xmt,
            source_stream,
            host: projection_host,
        },
        annotations,
    )?;
    attach_blend_supports(ir, pending_blend_supports, surfaces_by_xmt);
    attach_intersection_supports(ir, pending_intersection_supports, surfaces_by_xmt);
    Ok(())
}

fn project_stream_topology(
    ctx: &DecodeContext<'_>,
    state: &mut DecodeState,
    pass: &StreamPass<'_, '_>,
    carriers: &StreamCarriers,
    budgets: &DecodeBudgets<'_>,
    intersection_index: &mut IntersectionIncidenceIndex,
    (refused_carriers, part_stream, procedural_start): (
        &BTreeMap<u32, Identity>,
        &PartStream,
        usize,
    ),
) -> Result<(TopologyProjection, IntersectionEntityStarts), CodecError> {
    let DecodeState {
        ir,
        annotations,
        projection_issues,
        parts,
        ..
    } = state;
    let ordinal = pass.ordinal;
    let projection_host = pass.projection_host;
    let view = pass.view;
    let graph = &view.graph;
    let source_stream = &pass.source_stream;
    let StreamCarriers {
        points_by_xmt,
        surfaces_by_xmt,
        curves_by_xmt,
        reversed_curves,
        pcurves_by_xmt,
        pcurve_supports_by_xmt,
        trim_ranges,
        extended_pcurve_domains,
        chart_fit_tolerances,
        ..
    } = carriers;
    let DecodeBudgets {
        exact_transfer_budget,
        adaptive_geometry_budget,
        completion_geometry_budget,
        fin_pcurve_check_budget,
        completion_ledger,
        ..
    } = budgets;
    let intersection_starts = IntersectionEntityStarts {
        loops: ir.geometry.loops.len(),
        faces: ir.geometry.faces.len(),
        edges: ir.geometry.edges.len(),
        coedges: ir.geometry.coedges.len(),
        pcurves: ir.geometry.pcurves.len(),
        procedural_curves: procedural_start,
    };
    adaptive_geometry_budget.clear_blend_frame_cache();
    completion_geometry_budget.clear_blend_frame_cache();
    let framed: BTreeSet<u32> = if projection_host.stored_ownership {
        view.primary
            .as_ref()
            .map(|records| records.nodes().map(|node| node.index()).collect())
            .unwrap_or_default()
    } else {
        BTreeSet::new()
    };
    let max_workers = cadmpeg_core::parallelism();
    let emit_permit = max_workers
        .checked_sub(1)
        .filter(|&extra| extra > 0)
        .and_then(|extra| pass.host.hooks.fit_workers(extra));
    let emit_workers = emit_permit
        .as_ref()
        .map_or(max_workers, |permit| 1 + permit.count());
    let topology_projection = emit_topology(
        ctx,
        ir,
        &TopologyStream {
            stream_index: ordinal,
            graph,
            points: points_by_xmt,
            surfaces: surfaces_by_xmt,
            refused_carriers,
            framed: &framed,
            curves: curves_by_xmt,
            reversed_curves,
            pcurves: pcurves_by_xmt,
            pcurve_supports: pcurve_supports_by_xmt,
            trimmed_curves: &view.trimmed_curves,
            surface_curves: &view.surface_curves,
            trim_ranges,
            extended_pcurve_domains,
            chart_fit_tolerances,
            source_stream,
            intersection_starts,
            procedural_start,
            host: projection_host,
        },
        annotations,
        intersection_index,
        &TopologyBudgets {
            exact_transfer: exact_transfer_budget,
            completion_ledger,
            adaptive_geometry: adaptive_geometry_budget,
            completion_geometry: completion_geometry_budget,
            fin_pcurve_check: fin_pcurve_check_budget,
            workers: emit_workers,
        },
        TopologyLosses {
            issues: projection_issues,
            parts,
            part_stream,
        },
    )?;
    drop(emit_permit);
    Ok((topology_projection, intersection_starts))
}

fn complete_stream_lanes(
    ctx: &DecodeContext<'_>,
    state: &mut DecodeState,
    pass: &StreamPass<'_, '_>,
    carriers: &StreamCarriers,
    budgets: &DecodeBudgets<'_>,
    topology_projection: TopologyProjection,
    (first_surface, intersection_starts, stated_lanes): (
        usize,
        IntersectionEntityStarts,
        &BTreeSet<(usize, usize)>,
    ),
) -> Result<(), CodecError> {
    crate::xt::carrier::blend::state_solved_blend_supports_in_rail_order(
        ctx,
        &mut state.ir,
        first_surface,
        &budgets.completion_geometry_budget,
    )?;
    let DecodeState {
        ir,
        annotations,
        native_facts,
        derived_bodies,
        model_endpoint_witnesses,
        support_uv_lane_geometry_exhausted,
        chart_edges,
        completed_rail_orders,
        ..
    } = state;
    let si = pass.si;
    let ordinal = pass.ordinal;
    let host = pass.host;
    let projection_host = pass.projection_host;
    let view = pass.view;
    let graph = &view.graph;
    let source_stream = &pass.source_stream;
    let StreamCarriers {
        pending_ext11_support_uv,
        validated_support_uv_lanes,
        ..
    } = carriers;
    let DecodeBudgets {
        transfer_budget,
        support_uv_validation_budget,
        support_budget,
        coupled_support_budget,
        adaptive_geometry_budget,
        completion_geometry_budget,
        attachment_geometry_budget,
        fin_pcurve_check_budget,
        support_uv_geometry_budget,
        coupled_support_uv_geometry_budget,
        serialized_support_uv_geometry_budget,
        completion_ledger,
        ..
    } = budgets;
    let max_workers = cadmpeg_core::parallelism();
    let acquire_lane_workers = || {
        let permit = max_workers
            .checked_sub(1)
            .filter(|&extra| extra > 0)
            .and_then(|extra| pass.host.hooks.fit_workers(extra));
        let workers = permit
            .as_ref()
            .map_or(max_workers, |permit| 1 + permit.count());
        (permit, workers)
    };
    let (permit, lane_workers) = acquire_lane_workers();
    let support_uv_validation =
        invalidate_inconsistent_support_uv_with_validated_lanes_and_status_with_workers(
            ctx,
            ir,
            pending_ext11_support_uv,
            validated_support_uv_lanes,
            support_uv_validation_budget,
            completion_geometry_budget,
            (Some(SupportUvLaneWork::default()), lane_workers),
        )?;
    drop(permit);
    *support_uv_lane_geometry_exhausted |= support_uv_validation.lane_geometry_exhausted;
    let newly_validated_endpoint_witnesses = support_uv_validation.endpoint_witnesses;
    serialized_support_uv_geometry_budget.clear_blend_frame_cache();
    let before_serialized = crate::xt::carrier::blend::CompletedRailOrders::stated_lanes(
        ir,
        intersection_starts.procedural_curves,
    );
    let (permit, lane_workers) = acquire_lane_workers();
    serialized_support_uv_geometry_budget.with_workers(lane_workers, || {
        complete_ext11_support_uv_with_budget(
            ir,
            pending_ext11_support_uv,
            serialized_support_uv_geometry_budget,
        )
    })?;
    drop(permit);
    let mut stated_lanes = stated_lanes.clone();
    stated_lanes.extend(
        crate::xt::carrier::blend::CompletedRailOrders::stated_lanes(
            ir,
            intersection_starts.procedural_curves,
        )
        .difference(&before_serialized),
    );
    support_uv_geometry_budget.clear_blend_frame_cache();
    coupled_support_uv_geometry_budget.clear_blend_frame_cache();
    complete_parameterization_equivalent_support_uv(ir)?;
    let mut completed_endpoint_witnesses = BTreeMap::new();
    let derive_lanes = projection_host.derive_intersection_lanes;
    if derive_lanes {
        let (permit, lane_workers) = acquire_lane_workers();
        *support_uv_lane_geometry_exhausted |=
            complete_support_uv_with_budget_and_endpoint_witnesses(
                ir,
                pending_ext11_support_uv,
                (support_budget, support_uv_geometry_budget),
                (coupled_support_budget, coupled_support_uv_geometry_budget),
                SupportUvCompletionScope {
                    raises: completion_ledger,
                    endpoint_witnesses: &mut completed_endpoint_witnesses,
                    lane_work: crate::xt::carrier::support_uv::SupportUvLaneWork::default(),
                    workers: lane_workers,
                },
            )?;
        drop(permit);
        stated_lanes.retain(|&(position, side)| {
            ir.geometry
                .procedural_curves
                .get(position)
                .is_some_and(|procedural| !completion_ledger.chart_completed(&procedural.id, side))
        });
    }
    completion_geometry_budget.clear_blend_frame_cache();
    if derive_lanes {
        let (permit, lane_workers) = acquire_lane_workers();
        completion_geometry_budget.with_workers(lane_workers, || {
            complete_intersection_pcurves_from_opposite_charts_with_budget(
                ir,
                (intersection_starts.procedural_curves, completion_ledger),
                transfer_budget,
                completion_geometry_budget,
            )
        })?;
        drop(permit);
    }
    let mut validated_endpoint_witnesses = topology_projection.endpoint_witnesses;
    extend_endpoint_witnesses(
        &mut validated_endpoint_witnesses,
        validated_support_uv_endpoint_witnesses(
            ir,
            pending_ext11_support_uv,
            validated_support_uv_lanes,
        ),
    );
    extend_endpoint_witnesses(
        &mut validated_endpoint_witnesses,
        newly_validated_endpoint_witnesses,
    );
    extend_endpoint_witnesses(
        &mut validated_endpoint_witnesses,
        validated_support_uv_endpoint_witnesses(
            ir,
            pending_ext11_support_uv,
            &completion_ledger.transferred_lanes(),
        ),
    );
    extend_endpoint_witnesses(
        &mut validated_endpoint_witnesses,
        completed_endpoint_witnesses,
    );
    copy_endpoint_witnesses(model_endpoint_witnesses, &validated_endpoint_witnesses);
    fin_pcurve_check_budget.clear_blend_frame_cache();
    let (permit, lane_workers) = acquire_lane_workers();
    let deferred_fins = attach_deferred_fin_pcurves_with_budget_and_workers_and_solves(
        ir,
        &topology_projection.deferred_fin_pcurves,
        fin_pcurve_check_budget,
        lane_workers,
        pass.host.hooks.replay_solves(),
    )?;
    drop(permit);
    if deferred_fins.assumed > 0 {
        native_facts.push(XtLoss::FinPcurveIncidenceAssumed {
            stream: si,
            count: deferred_fins.assumed,
        });
    }
    let rejected_fin_pcurves = topology_projection
        .rejected_fin_pcurves
        .checked_add(deferred_fins.rejected)
        .ok_or_else(|| CodecError::malformed("XT rejected FIN pcurve count overflows"))?;
    if rejected_fin_pcurves > 0 {
        native_facts.push(XtLoss::FinPcurveRejected {
            stream: si,
            count: rejected_fin_pcurves,
        });
    }
    if topology_projection.reanchored_edge_intervals > 0 {
        native_facts.push(XtLoss::EdgeIntervalReanchored {
            stream: si,
            count: topology_projection.reanchored_edge_intervals,
        });
    }
    if let Some((count, gap)) = topology_projection.off_chart_edge_intervals {
        native_facts.push(XtLoss::EdgeIntervalOffChart {
            stream: si,
            count,
            gap,
        });
    }
    if topology_projection.dropped_edge_intervals > 0 {
        native_facts.push(XtLoss::EdgeIntervalDropped {
            stream: si,
            count: topology_projection.dropped_edge_intervals,
        });
    }
    if let Some((count, gap)) = topology_projection.ring_start_conflicts {
        native_facts.push(XtLoss::RingEdgeStartConflict {
            stream: si,
            count,
            gap,
        });
    }
    let dropped_pcurve_intervals = topology_projection
        .dropped_pcurve_intervals
        .checked_add(deferred_fins.dropped_intervals)
        .ok_or_else(|| CodecError::malformed("XT dropped pcurve interval count overflows"))?;
    if dropped_pcurve_intervals > 0 {
        native_facts.push(XtLoss::PcurveIntervalDropped {
            stream: si,
            count: dropped_pcurve_intervals,
        });
    }
    if let Some(body) = topology_projection.derived_body {
        derived_bodies.push((body, derived_body_kind(graph)));
    }
    chart_edges.extend(topology_projection.chart_edges);
    let assumed_section_orders: BTreeSet<String> = [
        adaptive_geometry_budget,
        completion_geometry_budget,
        support_uv_geometry_budget,
        coupled_support_uv_geometry_budget,
        serialized_support_uv_geometry_budget,
    ]
    .into_iter()
    .flat_map(GeometryWorkBudget::take_blend_section_orders_assumed)
    .collect();
    if !assumed_section_orders.is_empty() {
        native_facts.push(XtLoss::CarrierBlendSectionOrderAssumed {
            stream: si,
            count: assumed_section_orders.len(),
        });
    }
    let (permit, lane_workers) = acquire_lane_workers();
    attachment_geometry_budget.with_workers(lane_workers, || {
        attach_completed_intersection_pcurves_for_stream_with_budget(
            ir,
            crate::xt::carrier::support_uv::IntersectionStream {
                graph,
                scope: &host.profiles.identity.scope(XtScopeRole::Stream(ordinal))?,
                coedge_start: intersection_starts.coedges,
                procedural_start: intersection_starts.procedural_curves,
                source_stream: source_stream.clone(),
                validated_endpoint_witnesses: &validated_endpoint_witnesses,
                profiles: host.profiles,
                raises: completion_ledger,
            },
            annotations,
            attachment_geometry_budget,
        )
    })?;
    drop(permit);
    let completion_budgets = [
        adaptive_geometry_budget,
        completion_geometry_budget,
        support_uv_geometry_budget,
        coupled_support_uv_geometry_budget,
        serialized_support_uv_geometry_budget,
        attachment_geometry_budget,
    ];
    let mut read = BTreeMap::new();
    for budget in completion_budgets {
        for (surface, starts) in budget.take_blend_section_orders_read() {
            read.entry(surface)
                .or_insert_with(BTreeSet::new)
                .extend(starts);
        }
    }
    let mut assumed = assumed_section_orders;
    assumed.extend(attachment_geometry_budget.take_blend_section_orders_assumed());
    completed_rail_orders.record(
        ir,
        (
            intersection_starts.procedural_curves,
            &stated_lanes,
            intersection_starts.pcurves,
        ),
        &assumed,
        &read,
    );
    Ok(())
}

fn complete_model_lanes(
    state: &mut DecodeState,
    host: &XtHost<'_>,
    parsed: &ParsedStreams<'_>,
    budgets: &DecodeBudgets<'_>,
) -> Result<(), CodecError> {
    let DecodeState {
        ir,
        annotations,
        native_facts,
        stream_tolerances,
        completion_streams,
        model_endpoint_witnesses,
        ..
    } = state;
    let DecodeBudgets {
        completion_geometry_budget,
        attachment_geometry_budget,
        completion_ledger,
        ..
    } = budgets;
    IntersectionIncidenceIndex::default().complete_from_model(ir);
    let mut batches = Vec::<(cadmpeg_ir::units::Tolerances, Vec<_>)>::new();
    for (si, ordinal, source_stream) in completion_streams.iter() {
        let inherited = batches
            .last()
            .map_or(ir.tolerances, |(tolerances, _)| *tolerances);
        let tolerances = stream_tolerances.get(si).copied().unwrap_or(inherited);
        let source = IntersectionCompletionSource {
            scope: host
                .profiles
                .identity
                .scope(XtScopeRole::Stream(*ordinal))?,
            graph: parsed.stream(*si).graph.as_ref(),
            source_stream: source_stream.clone(),
            coedge_start: 0,
            procedural_start: 0,
            profiles: host.profiles,
        };
        match batches.last_mut() {
            Some((shared, sources)) if *shared == tolerances => sources.push(source),
            _ => batches.push((tolerances, vec![source])),
        }
    }
    for (tolerances, sources) in batches {
        ir.tolerances = tolerances;
        let max_workers = cadmpeg_core::parallelism();
        let permit = max_workers
            .checked_sub(1)
            .filter(|&extra| extra > 0)
            .and_then(|extra| host.hooks.fit_workers(extra));
        let workers = permit
            .as_ref()
            .map_or(max_workers, |permit| 1 + permit.count());
        attachment_geometry_budget.with_workers(workers, || {
            attach_completed_intersection_pcurves_for_model_with_budget(
                ir,
                &sources,
                annotations,
                (model_endpoint_witnesses, completion_ledger),
                attachment_geometry_budget,
            )
        })?;
        drop(permit);
    }
    let (raise_permit, raise_workers) = {
        let max_workers = cadmpeg_core::parallelism();
        let permit = max_workers
            .checked_sub(1)
            .filter(|&extra| extra > 0)
            .and_then(|extra| host.hooks.fit_workers(extra));
        let workers = permit
            .as_ref()
            .map_or(max_workers, |permit| 1 + permit.count());
        (permit, workers)
    };
    let raises = raise_cache_tolerances_for_completed_lanes_with_workers(
        ir,
        completion_ledger,
        completion_geometry_budget,
        raise_workers,
    )?;
    drop(raise_permit);
    state_cache_raises(native_facts, raises);
    let off_edge_boundary_lanes = completion_ledger.off_edge_boundary_lanes(ir);
    if off_edge_boundary_lanes > 0 {
        native_facts.push(XtLoss::IntersectionOffEdgeBoundaryAssumed {
            count: off_edge_boundary_lanes,
        });
    }
    Ok(())
}

/// States the counts of `raises` in `facts`, in the place of earlier ones.
fn state_cache_raises(facts: &mut Vec<XtLoss>, CacheRaises { missed, unverified }: CacheRaises) {
    let stated = |fact: &XtLoss| {
        matches!(
            fact,
            XtLoss::IntersectionCacheToleranceRaised { .. }
                | XtLoss::IntersectionCacheToleranceUnverified { .. }
        )
    };
    let place = facts.iter().position(stated).unwrap_or(facts.len());
    facts.retain(|fact| !stated(fact));
    let counts = [
        (missed > 0).then_some(XtLoss::IntersectionCacheToleranceRaised { count: missed }),
        (unverified > 0)
            .then_some(XtLoss::IntersectionCacheToleranceUnverified { count: unverified }),
    ];
    facts.splice(place..place, counts.into_iter().flatten());
}

/// One loss emitted by [`XtDecode::finish_carriers`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CarrierLoss {
    /// Intersection support pcurves whose ends miss the solved curve were cleared.
    SupportPcurvesCleared(String),
    /// A spindle torus carries no sheet selection.
    TorusSheetUnresolved(String),
    /// A spindle torus sheet was assumed outside both tolerances.
    TorusSheetAssumed(String),
}

impl std::fmt::Display for CarrierLoss {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SupportPcurvesCleared(msg)
            | Self::TorusSheetUnresolved(msg)
            | Self::TorusSheetAssumed(msg) => f.write_str(msg),
        }
    }
}

/// Runs carrier finishing on a projected IR: clears off-contract intersection
/// support pcurves and states blend supports in rail order when `pre_cleared`
/// is `None` (otherwise reuses the count cleared earlier by the caller), then
/// states spindle torus sheets.
///
/// # Errors
///
/// Propagates resource refusals from pcurve checking, rail ordering, or torus
/// sheet selection.
pub fn finish_ir_carriers(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    pre_cleared: Option<usize>,
    torus_sheet_id: impl Fn(&cadmpeg_ir::ids::SurfaceId, u64) -> cadmpeg_ir::ids::ProceduralSurfaceId,
    on_loss: impl Fn(CarrierLoss) -> cadmpeg_ir::report::loss::LossNote,
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
    let cleared = match pre_cleared {
        Some(count) => count,
        None => {
            let cleared =
                crate::xt::emitted::project::site::clear_off_contract_support_pcurves(ctx, ir)?;
            // discarded-value: callers without CompletedRailOrders have no stats slot for rail counts
            let _ = state_blend_supports_in_rail_order_with_solves(
                ctx,
                ir,
                &crate::xt::carrier::blend::CompletedRailOrders::default(),
                None,
            )?;
            cleared
        }
    };
    let mut losses = Vec::new();
    if cleared > 0 {
        losses.push(on_loss(CarrierLoss::SupportPcurvesCleared(format!(
            "{cleared} intersection support pcurve(s) whose ends miss the solved curve are not transferred."
        ))));
    }
    cadmpeg_ir::eval::torus_sheet::state_spindle_sheets(
        ctx,
        ir,
        &mut losses,
        torus_sheet_id,
        |msg| on_loss(CarrierLoss::TorusSheetUnresolved(msg)),
        |msg| on_loss(CarrierLoss::TorusSheetAssumed(msg)),
    )?;
    Ok(losses)
}

impl XtDecode {
    /// Retains `bytes` on `unknown` once per host flag.
    ///
    /// # Errors
    ///
    /// Propagates the context retention budget refusal.
    pub fn retain_stream_once(
        ctx: &DecodeContext<'_>,
        retained: &mut bool,
        bytes: &[u8],
        reason: &'static str,
        unknown: &mut UnknownRecord,
    ) -> Result<(), CodecError> {
        if unknown.data().is_some() || *retained {
            return Ok(());
        }
        ctx.retain_bytes(cadmpeg_core::decode::u64_from_index(bytes.len()), reason)?;
        unknown.retain_data(bytes.to_vec());
        *retained = true;
        Ok(())
    }

    /// States the supports of the blends in rail order
    /// ([`state_blend_supports_in_rail_order_with_solves`]), with what this
    /// changes in the losses. A host whose hooks complete the boundaries calls
    /// it after that completion.
    ///
    /// # Errors
    ///
    /// Returns the budget refusal of a section evaluation.
    pub fn state_rail_orders(
        &mut self,
        ctx: &DecodeContext<'_>,
        solves: Option<&crate::xt::emitted::replay_solves::ReplaySolves>,
    ) -> Result<(), cadmpeg_core::decode::ResourceLimit> {
        let orders = state_blend_supports_in_rail_order_with_solves(
            ctx,
            &mut self.ir,
            &self.completed_rail_orders,
            solves,
        )?;
        self.stats.unconfirmed_pcurves = orders.unconfirmed_pcurves;
        state_cache_raises(&mut self.losses.native, orders.cache_raises);
        Ok(())
    }

    /// Runs the post-driver carrier finishing steps shared across all XT hosts:
    /// clears off-contract intersection support pcurves (when `state_rails` is
    /// true; otherwise [`decode`] already cleared them before rail ordering),
    /// orders blend supports into rail order (when `state_rails` is true), and
    /// states spindle torus sheets.
    ///
    /// # Errors
    ///
    /// Propagates resource refusals from pcurve checking, rail ordering, or
    /// torus sheet selection.
    pub fn finish_carriers(
        &mut self,
        ctx: &DecodeContext<'_>,
        solves: Option<&crate::xt::emitted::replay_solves::ReplaySolves>,
        state_rails: bool,
        torus_sheet_ns: &cadmpeg_ir::ids::IdentityNamespace,
        on_loss: impl Fn(CarrierLoss) -> cadmpeg_ir::report::loss::LossNote,
    ) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
        let pre_cleared = if state_rails {
            let cleared =
                crate::xt::emitted::project::site::clear_off_contract_support_pcurves_with_solves(
                    ctx,
                    &mut self.ir,
                    solves,
                )?;
            self.stats.cleared_support_pcurves = cleared;
            self.state_rail_orders(ctx, solves)?;
            cleared
        } else {
            self.stats.cleared_support_pcurves
        };
        finish_ir_carriers(
            ctx,
            &mut self.ir,
            Some(pre_cleared),
            |_, ordinal| cadmpeg_ir::ids::ProceduralSurfaceId::compose(torus_sheet_ns, ordinal),
            on_loss,
        )
    }

    /// Runs boundary completion, carrier finishing, and live annotation
    /// retention for an embedded Parasolid host that uses
    /// [`crate::xt::policy::CompositeProjectionPolicy`].
    ///
    /// # Errors
    ///
    /// Propagates resource and identity refusals from boundary completion or
    /// carrier finishing.
    pub fn complete_embedded_boundaries(
        &mut self,
        ctx: &DecodeContext<'_>,
        profiles: XtProfiles<'_>,
        stream: &cadmpeg_ir::StreamName,
        admit_reason: &'static str,
        torus_sheet_ns: &cadmpeg_ir::ids::IdentityNamespace,
        on_loss: impl Fn(CarrierLoss) -> cadmpeg_ir::report::loss::LossNote,
    ) -> Result<(Vec<cadmpeg_ir::report::loss::LossNote>, Vec<String>), CodecError> {
        let policy = crate::xt::policy::CompositeProjectionPolicy(
            crate::xt::policy::ParasolidProjectionPolicy::new(profiles),
        );
        let mut admission = crate::xt::emitted::project::ContextEdgeAdmission(ctx, admit_reason);
        let completion = crate::xt::emitted::project::site::complete_boundaries(
            ctx,
            None,
            self,
            &policy,
            stream,
            &mut admission,
        )?;
        let carrier_losses = self.finish_carriers(ctx, None, true, torus_sheet_ns, on_loss)?;
        crate::xt::project::retain_live_annotations(
            &self.ir,
            &self.unknowns,
            &mut self.annotations,
        );
        Ok((carrier_losses, completion.messages()))
    }
}

fn finish_decode(
    ctx: &DecodeContext<'_>,
    streams: &[XtStream<'_>],
    host: &mut XtHost<'_>,
    parsed: &mut ParsedStreams<'_>,
    state: DecodeState,
    budgets: DecodeBudgets<'_>,
    primary_facts: Vec<XtLoss>,
) -> Result<Result<XtDecode, XtRefused>, CodecError> {
    let DecodeState {
        mut ir,
        mut annotations,
        mut unknowns,
        stream_unknowns,
        counts,
        mut native_facts,
        mut projection_issues,
        given_up,
        parts,
        stored_resolutions,
        stream_tolerances: _,
        derived_bodies,
        completion_streams,
        model_endpoint_witnesses: _,
        support_uv_lane_geometry_exhausted,
        chart_edges,
        bounded_trims,
        mut completed_rail_orders,
        blend_boundaries,
        record_provenance,
    } = state;
    let DecodeBudgets {
        transfer_limit,
        support_uv_limit,
        geometry_limits,
        exact_transfer_budget,
        transfer_budget,
        support_uv_validation_budget,
        support_budget,
        coupled_support_budget,
        adaptive_geometry_budget,
        completion_geometry_budget,
        attachment_geometry_budget,
        fin_pcurve_check_budget: _,
        support_uv_geometry_budget,
        coupled_support_uv_geometry_budget,
        serialized_support_uv_geometry_budget,
        completion_ledger,
        point_chart_geometry_budget: _,
    } = budgets;
    let derives_lanes = host.hooks.derive_intersection_lanes()
        && !host
            .hooks
            .skip_lane_completion_for_bodies(&ir.geometry.bodies);
    completed_rail_orders.hold_departures(completion_ledger.take_departures());
    completed_rail_orders.hold_cache_checks(completion_ledger.take_cache_checks());
    let lane_attempts = completion_ledger.into_attempts(&ir, derives_lanes);

    if counts.points == 0
        && counts.surfaces() == 0
        && counts.curves() == 0
        && ir.geometry.faces.is_empty()
        && ir.geometry.edges.is_empty()
    {
        return Ok(Err(XtRefused { given_up }));
    }
    let (cleared_support_pcurves, unconfirmed_pcurves) = if host.hooks.completes_boundaries() {
        (0, 0)
    } else {
        let cleared =
            crate::xt::emitted::project::site::clear_off_contract_support_pcurves_with_solves(
                ctx, &mut ir, None,
            )?;
        let orders = state_blend_supports_in_rail_order_with_solves(
            ctx,
            &mut ir,
            &completed_rail_orders,
            None,
        )?;
        state_cache_raises(&mut native_facts, orders.cache_raises);
        (cleared, orders.unconfirmed_pcurves)
    };
    let transfer_facts = transfer_stream_extras(
        ctx,
        &mut ir,
        &mut annotations,
        parsed,
        &completion_streams,
        host,
    )?;

    ir.source = Some(host.hooks.source_meta(parsed)?);
    let (admitted, operation) = host.hooks.admitted_entities();
    ctx.admit_entities(
        cadmpeg_core::decode::u64_from_index(ir.entity_count()),
        admitted,
        operation,
    )?;
    host.hooks.extract_native(ctx, parsed)?;
    host.hooks.apply_body_selection(&mut ir)?;
    native_facts.extend(state_held_body_tolerances(&mut ir, &stored_resolutions));
    classify_body_kinds(&mut ir);
    for (id, source) in derived_bodies {
        if let DerivedBodyKind::Agreed(kind) = source {
            if let Some(body) = ir.geometry.bodies.iter_mut().find(|body| body.id == id) {
                body.kind = kind;
            }
        }
        host.hooks.body_hierarchy_derived(source);
    }
    apply_stored_body_kinds(&mut ir, parsed, streams, host)?;
    classify_shell_roles(&mut ir, parsed, streams, host)?;
    host.hooks
        .attach_native(ctx, &mut ir, &mut annotations, &mut unknowns)?;
    for (si, unknown_index) in stream_unknowns {
        host.hooks
            .retain_stream_data(ctx, si, &streams[si], &mut unknowns[unknown_index])?;
    }
    drop_unused_carriers(ctx, &mut ir, &[], |carrier| match carrier {
        Carrier::Surface(surface) => matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        ),
        Carrier::Curve(curve) => matches!(
            curve.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
        ),
        Carrier::ProceduralSurface(_) | Carrier::ProceduralCurve(_) => false,
    })?;
    {
        let fallback_projection = ParasolidProjectionPolicy::new(host.profiles);
        let projection: &dyn EmittedProjectionHost = match host.hooks.projection() {
            Some(projection) => projection,
            None => &fallback_projection,
        };
        let projection_host = XtProjectionHost {
            profiles: host.profiles,
            projection,
            container_stream: host.container_stream.clone(),
            chart_edge_tolerance: host.hooks.chart_edge_tolerance(),
            ring_partners: host.hooks.ring_partners(),
            unpaired_fin_link: host.hooks.unpaired_fin_link(),
            dummy_fin_end: host.hooks.dummy_fin_end(),
            derive_intersection_lanes: host.hooks.derive_intersection_lanes(),
            stored_ownership: host.hooks.requires_stored_ownership(),
            chain_cut_loops: if host.hooks.keeps_loops_before_chain_cut() {
                ChainCutLoops::Keep
            } else {
                ChainCutLoops::Drop
            },
        };
        finalize_point_topology(&mut ir, &mut annotations, &projection_host)?;
    }
    let referenced_pcurves: HashSet<&str, cadmpeg_ir::identity_hash::FastBuildHasher> = ir
        .geometry
        .coedges
        .iter()
        .flat_map(|coedge| coedge.pcurves.iter().map(|pcurve| pcurve.pcurve.as_str()))
        .collect();
    ir.geometry
        .pcurves
        .retain(|pcurve| referenced_pcurves.contains(pcurve.id.as_str()));
    {
        let fallback_projection = ParasolidProjectionPolicy::new(host.profiles);
        let projection: &dyn EmittedProjectionHost = match host.hooks.projection() {
            Some(projection) => projection,
            None => &fallback_projection,
        };
        retain_live_unknown_links(&ir, &mut unknowns, &mut annotations, projection)?;
    }
    let mut annotations = annotations.build();
    if !record_provenance {
        annotations.provenance.clear();
    }
    let stated_faces: HashSet<&str, cadmpeg_ir::identity_hash::FastBuildHasher> = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.id.as_str())
        .collect();
    projection_issues.retain(|issue| {
        issue
            .partial_face()
            .is_none_or(|face| stated_faces.contains(face.as_str()))
    });
    let completion = CompletionBudgetStatus {
        pcurves: PcurveCompletionStatus {
            exact_boundary_exhausted: transfer_budget_exhausted(&exact_transfer_budget),
            transfer_exhausted: transfer_budget_exhausted(&transfer_budget),
            geometry_exhausted: completion_geometry_budget.exhausted()
                || attachment_geometry_budget.exhausted(),
        },
        serialized: SupportUvPhaseStatus {
            samples_exhausted: support_uv_budget_exhausted(&support_uv_validation_budget),
            geometry_exhausted: serialized_support_uv_geometry_budget.exhausted(),
        },
        direct: SupportUvPhaseStatus {
            samples_exhausted: support_uv_budget_exhausted(&support_budget),
            geometry_exhausted: support_uv_geometry_budget.exhausted(),
        },
        coupled: SupportUvPhaseStatus {
            samples_exhausted: support_uv_budget_exhausted(&coupled_support_budget),
            geometry_exhausted: coupled_support_uv_geometry_budget.exhausted(),
        },
        support_uv_lane_geometry_exhausted,
        transfer_limit,
        support_uv_limit,
        geometry_limits,
    };
    let stats = XtStats {
        counts,
        streams: XtStreamCensus::from_kinds(streams.iter().map(|stream| stream.kind)),
        completion,
        adaptive_geometry_exhausted: adaptive_geometry_budget.exhausted(),
        lane_attempts,
        unconfirmed_pcurves,
        cleared_support_pcurves,
    };
    let bounded_charts = bounded_chart_supports(&ir, bounded_trims);
    let mut decoded = XtDecode {
        ir,
        annotations,
        unknowns,
        remainder: Vec::new(),
        projection_issues,
        losses: XtLossFacts {
            primary: primary_facts,
            native: native_facts,
            transfer: transfer_facts,
        },
        stats,
        given_up,
        parts: Some(parts),
        chart_edges,
        bounded_charts,
        completed_rail_orders,
        blend_boundaries,
    };
    if !host.hooks.completes_boundaries() {
        complete_blend_boundaries(ctx, &mut decoded)?;
        run_charts_through_vertices(&mut decoded.ir.geometry);
    }
    Ok(Ok(decoded))
}

/// States the document tolerances of `ir` from the `res_linear` its held
/// bodies store (`parasolid.md` §8), and returns the facts of the held bodies
/// whose value states no linear precision.
pub fn state_held_body_tolerances(
    ir: &mut CadIr,
    stored_resolutions: &BTreeMap<BodyId, Option<f64>>,
) -> Vec<XtLoss> {
    let mut precisions = Vec::new();
    let mut facts = Vec::new();
    for body in &ir.geometry.bodies {
        let res_linear = stored_resolutions.get(&body.id).copied().flatten();
        if let Some(precision) = res_linear.and_then(crate::precision::linear_precision) {
            precisions.push(precision);
            continue;
        }
        facts.push(match res_linear {
            Some(res_linear) => XtLoss::BodyResolutionInvalid {
                body: body.id.clone(),
                res_linear,
            },
            None => XtLoss::BodyResolutionUnread {
                body: body.id.clone(),
            },
        });
    }
    ir.tolerances = crate::precision::part_tolerances(precisions);
    facts
}

pub(crate) fn part_streams(
    host: &XtHost<'_>,
    streams: &[XtStream<'_>],
) -> Result<Vec<PartStream>, CodecError> {
    let fallback_projection = ParasolidProjectionPolicy::new(host.profiles);
    let projection: &dyn EmittedProjectionHost = match host.hooks.projection() {
        Some(projection) => projection,
        None => &fallback_projection,
    };
    let container_scope = host.profiles.identity.scope(XtScopeRole::Container)?;
    let mut named = Vec::new();
    for (index, stream) in streams.iter().enumerate() {
        if stream.kind == XtKind::Preview {
            continue;
        }
        let ordinal = stream_ordinal(host.stream_base, index)?;
        let name = match host.hooks.stream_name(index, stream) {
            Some(name) => name,
            None => projection
                .stream_handle(ordinal, stream.kind.label())?
                .name()
                .clone(),
        };
        let part_name = host
            .hooks
            .part_stream_name(index, stream)
            .unwrap_or_else(|| name.clone());
        named.push(PartStream {
            index,
            ordinal,
            name,
            part_name,
            holder: container_scope.id_from_display_kind(
                host.profiles.identity.kind(XtIdentityKind::RetainedStream),
                ordinal,
            )?,
        });
    }
    Ok(named)
}

fn transfer_stream_extras(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    parsed: &ParsedStreams<'_>,
    streams: &[(usize, usize, StreamHandle)],
    host: &XtHost<'_>,
) -> Result<Vec<XtLoss>, CodecError> {
    let (profiles, layout) = (host.profiles, host.profile);
    let fallback_projection = ParasolidProjectionPolicy::new(profiles);
    let projection: &dyn EmittedProjectionHost = match host.hooks.projection() {
        Some(projection) => projection,
        None => &fallback_projection,
    };
    let mut wires = Vec::new();
    let mut local_curves = Vec::new();
    for (si, ordinal, source_stream) in streams {
        let extras = parsed
            .primary(*si)
            .map(extras_from_records)
            .unwrap_or_default();
        attach_faceless_solid_regions(ir, profiles, *ordinal, &extras.faceless_solid_regions)?;
        if let Some(wire) = stream_wire(ctx, parsed, *si, *ordinal, &extras, profiles, layout)? {
            wires.push((source_stream.clone(), wire));
        }
        if !extras.coedge_curves.is_empty() {
            local_curves.push(stream_coedge_curves(
                parsed, *si, *ordinal, &extras, profiles, layout,
            )?);
        }
    }
    let mut facts = attach_wire_topology(ir, annotations, (profiles, projection), &wires)?;
    facts.extend(attach_coedge_curves(ir, profiles, local_curves)?);
    Ok(facts)
}

fn attach_faceless_solid_regions(
    ir: &mut CadIr,
    profiles: XtProfiles<'_>,
    ordinal: usize,
    regions: &[(u32, u32)],
) -> Result<(), CodecError> {
    if regions.is_empty() {
        return Ok(());
    }
    let scope = profiles.identity.scope(XtScopeRole::Stream(ordinal))?;
    for (region_xmt, body_xmt) in regions {
        let body: cadmpeg_ir::ids::BodyId =
            scope.id_from_display_kind(profiles.identity.kind(XtIdentityKind::Body), *body_xmt)?;
        let region: cadmpeg_ir::ids::RegionId = scope
            .id_from_display_kind(profiles.identity.kind(XtIdentityKind::Region), *region_xmt)?;
        if ir.geometry.regions.iter().any(|known| known.id == region) {
            continue;
        }
        if !ir.geometry.bodies.iter().any(|known| known.id == body) {
            continue;
        }
        ir.geometry
            .regions
            .push(cadmpeg_ir::topology::Region::new(region, body, Vec::new()));
    }
    Ok(())
}

fn stream_ordinal(base: usize, index: usize) -> Result<usize, CodecError> {
    base.checked_add(index)
        .ok_or_else(|| CodecError::malformed("XT stream ordinal overflows"))
}

fn attach_blend_supports(
    ir: &mut CadIr,
    pending: &[(usize, [u32; 2], [f64; 2])],
    surfaces_by_xmt: &BTreeMap<u32, SurfaceId>,
) {
    for (procedural_index, support_xmts, offsets) in pending {
        let Some(procedural) = ir.geometry.procedural_surfaces.get_mut(*procedural_index) else {
            continue;
        };
        procedural.edit_definition(|definition| {
            let ProceduralSurfaceDefinition::Blend(definition_payload) = definition else {
                return;
            };
            let mut supports = definition_payload.supports().clone();
            for (side, support) in supports.iter_mut().enumerate() {
                if support.is_none() {
                    *support = surfaces_by_xmt.get(&support_xmts[side]).map(|surface| {
                        crate::xt::carrier::blend::support_from_offset(
                            surface.clone(),
                            offsets[side],
                        )
                    });
                }
            }
            definition_payload.set_supports(supports);
        });
    }
}

fn attach_intersection_supports(
    ir: &mut CadIr,
    pending: &[(ProceduralCurveId, usize, u32)],
    surfaces_by_xmt: &BTreeMap<u32, SurfaceId>,
) {
    if pending.is_empty() {
        return;
    }
    let mut positions: HashMap<String, usize, cadmpeg_ir::identity_hash::FastBuildHasher> =
        HashMap::default();
    for (position, procedural) in ir.geometry.procedural_curves.iter().enumerate() {
        positions
            .entry(procedural.id.as_str().to_owned())
            .or_insert(position);
    }
    for (procedural_id, side, xmt) in pending {
        let Some(surface) = surfaces_by_xmt.get(xmt) else {
            continue;
        };
        let Some(context) = positions
            .get(procedural_id.as_str())
            .and_then(|&position| ir.geometry.procedural_curves.get_mut(position))
            .and_then(ProceduralCurve::intersection_context_mut)
        else {
            continue;
        };
        context.set_surface(*side, Some(surface.clone()));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SupportPass {
    Defer,
    Final,
}

/// Bound each `TRIMMED_CURVE` on a degree-1 intersection chart whose stored
/// parameters leave the chart's knot domain: the trim's curve is the chart
/// between the stored parameters, with the stored points as its end poles and
/// the stored parameters as its end knots (spec §7.3), repeating a closed
/// chart past its seam. A stored point farther than the chart's fit
/// tolerance from the chart leaves the trim on the chart.
///
/// Returns the id, chart construction, chart fit tolerance and record offset of
/// each bounded curve.
fn bound_chart_trims(
    ir: &mut CadIr,
    view: &crate::xt::graph::StreamView<'_>,
    curves: &mut BTreeMap<u32, CurveId>,
    trim_ranges: &mut BTreeMap<u32, [f64; 2]>,
    turned_chord_charts: &BTreeSet<CurveId>,
    mint: impl Fn(u32) -> Result<CurveId, CodecError>,
) -> Result<Vec<(CurveId, ProceduralCurveId, f64, usize)>, CodecError> {
    use crate::xt::emitted::carrier::{
        ends_on_chart, CurveCarrier, IntersectionCarrier, IntersectionSupportData,
    };
    let mut bounded = Vec::new();
    if view.trimmed_curves.is_empty() {
        return Ok(bounded);
    }
    let mut positions: HashMap<CurveId, usize, cadmpeg_ir::identity_hash::FastBuildHasher> = ir
        .geometry
        .curves
        .iter()
        .enumerate()
        .map(|(index, curve)| (curve.id.clone(), index))
        .collect();
    let constructions: HashMap<
        &ProceduralCurveId,
        usize,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    > = ir
        .geometry
        .procedural_curves
        .iter()
        .enumerate()
        .map(|(index, procedural)| (&procedural.id, index))
        .collect();
    let mut bounded_curves = Vec::new();
    let stated = cadmpeg_core::decode::unique_keys(view.trimmed_curves.iter().map(|trim| trim.xmt));
    for trim in &view.trimmed_curves {
        if !stated.contains(&trim.xmt) {
            continue;
        }
        let Some(basis_id) = curves.get(&trim.state.basis()) else {
            continue;
        };
        if curves.get(&trim.xmt) != Some(basis_id) {
            continue;
        }
        let Some(basis) = positions
            .get(basis_id)
            .and_then(|&index| ir.geometry.curves.get(index))
        else {
            continue;
        };
        let Some(construction) = basis.geometry.procedural_construction() else {
            continue;
        };
        let Some(SolvedCurveGeometry::Nurbs(chart)) = basis.geometry.solved() else {
            continue;
        };
        if chart.degree() != 1 || chart.periodic() {
            continue;
        }
        let parameters = trim.state.parameters();
        if !turned_chord_charts.contains(basis_id) && ends_on_chart(chart, parameters) {
            continue;
        }
        let Some(fit_tolerance) = constructions
            .get(construction)
            .and_then(|&index| ir.geometry.procedural_curves.get(index))
            .filter(|procedural| {
                matches!(
                    procedural.definition(),
                    ProceduralCurveDefinition::Intersection { .. }
                )
            })
            .and_then(cadmpeg_ir::geometry::ProceduralCurve::cache_fit_tolerance)
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get)
        else {
            continue;
        };
        let carrier = IntersectionCarrier {
            carrier: CurveCarrier {
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(chart.clone())),
                parameter_range: None,
            },
            support_data: IntersectionSupportData {
                supports: [0, 0],
                fit_tolerance_mm: Some(fit_tolerance),
            },
        };
        let points = trim.state.points().map(Point3::from);
        let Some(sub) = carrier.bounded(points, parameters) else {
            continue;
        };
        let Some(range) = sub
            .carrier
            .parameter_range
            .map(cadmpeg_ir::scalar::FiniteVector::get)
        else {
            continue;
        };
        let id = mint(trim.xmt)?;
        if positions.contains_key(&id) {
            continue;
        }
        bounded_curves.push(Curve {
            source_object: basis.source_object.clone(),
            ..Curve::new(id.clone(), sub.carrier.geometry)
        });
        let construction = construction.clone();
        positions.insert(id.clone(), usize::MAX);
        curves.insert(trim.xmt, id.clone());
        trim_ranges.insert(trim.xmt, range);
        bounded.push((id, construction, fit_tolerance, trim.pos));
    }
    drop(constructions);
    ir.geometry.curves.append(&mut bounded_curves);
    Ok(bounded)
}

fn bounded_chart_supports(
    ir: &CadIr,
    bounded: Vec<(CurveId, ProceduralCurveId, f64)>,
) -> BTreeMap<CurveId, BoundedChart> {
    if bounded.is_empty() {
        return BTreeMap::new();
    }
    let records = TopologyRecords::new(&ir.geometry);
    bounded
        .into_iter()
        .filter_map(|(curve, construction, fit_tolerance)| {
            let ProceduralCurveDefinition::Intersection { context, .. } = records
                .procedural_curves(construction.as_str())
                .map(cadmpeg_ir::geometry::ProceduralCurve::definition)?
            else {
                return None;
            };
            let [first, second] = context.sides();
            let supports = [first.surface.clone()?, second.surface.clone()?];
            Some((
                curve,
                BoundedChart {
                    supports,
                    fit_tolerance,
                },
            ))
        })
        .collect()
}

struct CarrierBindings<'m> {
    surfaces: &'m BTreeMap<u32, SurfaceId>,
    curves: &'m mut BTreeMap<u32, CurveId>,
    pcurves: &'m mut BTreeMap<u32, PcurveId>,
    pcurve_supports: &'m mut BTreeMap<u32, SurfaceId>,
    trim_ranges: &'m mut BTreeMap<u32, [f64; 2]>,
    normalized_pcurves: &'m mut BTreeSet<PcurveId>,
    invalid_pcurves: &'m mut BTreeSet<PcurveId>,
}

impl CarrierBindings<'_> {
    fn valid_pcurve(&self, xmt: u32) -> Option<PcurveId> {
        let pcurve = self.pcurves.get(&xmt)?;
        (!self.invalid_pcurves.contains(pcurve)).then(|| pcurve.clone())
    }

    /// Takes the invalid pcurves from every record that was bound to them
    /// before they were found invalid. A trim keeps the range of its curve.
    fn release_invalid_pcurves(&mut self) {
        if self.invalid_pcurves.is_empty() {
            return;
        }
        let invalid = &*self.invalid_pcurves;
        let (curves, supports, ranges) = (
            &*self.curves,
            &mut *self.pcurve_supports,
            &mut *self.trim_ranges,
        );
        self.pcurves.retain(|xmt, pcurve| {
            let valid = !invalid.contains(pcurve);
            if !valid {
                supports.remove(xmt);
                if !curves.contains_key(xmt) {
                    ranges.remove(xmt);
                }
            }
            valid
        });
    }
}

fn bind_trims_and_surface_curves(
    ir: &mut CadIr,
    view: &crate::xt::graph::StreamView<'_>,
    bindings: &mut CarrierBindings<'_>,
    pass: SupportPass,
) {
    if view.trimmed_curves.is_empty() && view.surface_curves.is_empty() {
        return;
    }
    let curve_indices: std::collections::HashMap<
        CurveId,
        usize,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    > = if view.trimmed_curves.is_empty() {
        std::collections::HashMap::default()
    } else {
        ir.geometry
            .curves
            .iter()
            .enumerate()
            .map(|(index, curve)| (curve.id.clone(), index))
            .collect()
    };
    let surface_indices: std::collections::HashMap<
        SurfaceId,
        usize,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    > = if view.surface_curves.is_empty() {
        std::collections::HashMap::default()
    } else {
        ir.geometry
            .surfaces
            .iter()
            .enumerate()
            .map(|(index, surface)| (surface.id.clone(), index))
            .collect()
    };
    let parameter_maps = SupportParameterMaps::default();
    let pcurve_indices: std::collections::HashMap<
        PcurveId,
        usize,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    > = if bindings.pcurves.is_empty() {
        std::collections::HashMap::default()
    } else {
        ir.geometry
            .pcurves
            .iter()
            .enumerate()
            .map(|(index, pcurve)| (pcurve.id.clone(), index))
            .collect()
    };
    let mut trim_curve_done = vec![false; view.trimmed_curves.len()];
    let mut trim_pcurve_settled = vec![false; view.trimmed_curves.len()];
    let mut sc_pcurve_settled = vec![false; view.surface_curves.len()];
    let mut sc_orig_done = vec![false; view.surface_curves.len()];
    let mut pcurve_last_tol_si: Vec<Option<usize>> = if pcurve_indices.is_empty() {
        Vec::new()
    } else {
        (0..ir.geometry.pcurves.len()).map(|_| None).collect()
    };
    let trims = &view.trimmed_curves;
    let order = referenced_first(
        trims
            .iter()
            .map(|trim| trim.xmt)
            .chain(view.surface_curves.iter().map(|curve| curve.xmt))
            .collect::<Vec<_>>()
            .into_iter(),
        |index| match trims.get(index) {
            Some(trim) => [Some(trim.state.basis()), None],
            None => {
                let state = &view.surface_curves[index - trims.len()].state;
                [Some(state.pcurve()), state.original()]
            }
        },
    );
    loop {
        // A pass that unbinds a pcurve marks it as invalid.
        let known = [
            bindings.curves.len(),
            bindings.pcurves.len(),
            bindings.pcurve_supports.len(),
            bindings.invalid_pcurves.len(),
        ];
        'records: for &index in &order {
            if let Some(trim) = trims.get(index) {
                let ti = index;
                if !trim_curve_done[ti] {
                    if let Some(basis_ref) = bindings.curves.get(&trim.state.basis()) {
                        let basis = basis_ref.clone();
                        let parameters = curve_indices
                            .get(&basis)
                            .and_then(|index| ir.geometry.curves.get(*index))
                            .and_then(|curve| {
                                let raw = trim.state.parameters();
                                curve.geometry.solved().map_or(Some(raw), |solved| {
                                    bound_trim_range_solved(solved, raw)
                                })
                            });
                        bindings.curves.insert(trim.xmt, basis);
                        if let Some(parameters) = parameters {
                            if !trim_pcurve_settled[ti] {
                                bindings.trim_ranges.insert(trim.xmt, parameters);
                            }
                        }
                        trim_curve_done[ti] = true;
                    }
                }
                if !trim_pcurve_settled[ti] {
                    if let Some(pcurve) = bindings.valid_pcurve(trim.state.basis()) {
                        let parameters = pcurve_indices
                            .get(&pcurve)
                            .and_then(|index| ir.geometry.pcurves.get(*index))
                            .map_or(trim.state.parameters(), |carrier| {
                                canonical_pcurve_trim_range(
                                    &carrier.geometry,
                                    trim.state.parameters(),
                                )
                            });
                        let normalized = bindings.normalized_pcurves.contains(&pcurve);
                        bindings.pcurves.insert(trim.xmt, pcurve);
                        let has_support = if let Some(support) =
                            bindings.pcurve_supports.get(&trim.state.basis())
                        {
                            let support = support.clone();
                            bindings.pcurve_supports.insert(trim.xmt, support);
                            true
                        } else {
                            false
                        };
                        bindings.trim_ranges.insert(trim.xmt, parameters);
                        if normalized && has_support {
                            trim_pcurve_settled[ti] = true;
                        }
                    }
                }
                continue;
            }
            let si = index - trims.len();
            let surface_curve = &view.surface_curves[si];
            if !sc_pcurve_settled[si] {
                'pcurve: {
                    let Some(pcurve) = bindings.valid_pcurve(surface_curve.state.pcurve()) else {
                        break 'pcurve;
                    };
                    if !bindings.normalized_pcurves.contains(&pcurve) {
                        let support = bindings
                            .surfaces
                            .get(&surface_curve.state.surface())
                            .and_then(|id| surface_indices.get(id))
                            .and_then(|index| ir.geometry.surfaces.get(*index))
                            .map(|surface| &surface.geometry);
                        if support.is_none() && pass == SupportPass::Defer {
                            break 'pcurve;
                        }
                        let parameter_map =
                            support.and_then(|support| parameter_maps.get(ir, support));
                        let late_support_units_known =
                            pass == SupportPass::Defer || parameter_map.is_some();
                        let normalized = if let (true, Some(support), Some(carrier)) = (
                            late_support_units_known,
                            support,
                            pcurve_indices
                                .get(&pcurve)
                                .and_then(|index| ir.geometry.pcurves.get_mut(*index)),
                        ) {
                            match parameter_map {
                                Some(map) => {
                                    normalize_pcurve_parameters_by(&mut carrier.geometry, map)
                                }
                                None => normalize_pcurve_parameters(&mut carrier.geometry, support),
                            }
                            .is_some()
                        } else {
                            false
                        };
                        if !normalized {
                            bindings.pcurves.remove(&surface_curve.state.pcurve());
                            bindings.invalid_pcurves.insert(pcurve.clone());
                            trim_curve_done.fill(false);
                            continue 'records;
                        }
                        bindings.normalized_pcurves.insert(pcurve.clone());
                    }
                    if let Some(&pcurve_idx) = pcurve_indices.get(&pcurve) {
                        if let Some(carrier) = ir.geometry.pcurves.get_mut(pcurve_idx) {
                            let fit_tolerance = decoded_tolerance(
                                surface_curve.state.tolerance().get(),
                            )
                            .map(|tolerance| {
                                cadmpeg_ir::geometry::legacy_cache::FitTolerance::from(
                                    cadmpeg_ir::scalar::NonNegativeReal::from(
                                        cadmpeg_ir::scalar::PositiveReal::from_assigned_length(
                                            tolerance,
                                        ),
                                    ),
                                )
                            });
                            let last_si = pcurve_last_tol_si.get_mut(pcurve_idx);
                            match &mut carrier.metadata {
                                cadmpeg_ir::geometry::pcurve::PcurveMetadata::General {
                                    form: metadata,
                                } => {
                                    if last_si
                                        .as_deref()
                                        .is_none_or(|prev| prev.is_none_or(|p| si >= p))
                                    {
                                        metadata.set_fit_tolerance(fit_tolerance);
                                        if let Some(slot) = last_si {
                                            *slot = Some(si);
                                        }
                                    }
                                }
                                cadmpeg_ir::geometry::pcurve::PcurveMetadata::AsmInline {
                                    form: inline,
                                } => {
                                    if let Some(fit_tolerance) = fit_tolerance {
                                        if last_si
                                            .as_deref()
                                            .is_none_or(|prev| prev.is_none_or(|p| si >= p))
                                        {
                                            inline.set_fit_tolerance(fit_tolerance);
                                            if let Some(slot) = last_si {
                                                *slot = Some(si);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    bindings.pcurves.insert(surface_curve.xmt, pcurve);
                    let has_range = if let Some(range) = bindings
                        .trim_ranges
                        .get(&surface_curve.state.pcurve())
                        .copied()
                    {
                        bindings
                            .trim_ranges
                            .entry(surface_curve.xmt)
                            .or_insert(range);
                        true
                    } else {
                        false
                    };
                    let has_support = if let Some(support) =
                        bindings.surfaces.get(&surface_curve.state.surface())
                    {
                        bindings
                            .pcurve_supports
                            .insert(surface_curve.xmt, support.clone());
                        true
                    } else {
                        false
                    };
                    if has_range && has_support {
                        sc_pcurve_settled[si] = true;
                    }
                }
            }
            if !sc_orig_done[si] {
                if let Some(original) = surface_curve
                    .state
                    .original()
                    .and_then(|original| bindings.curves.get(&original))
                {
                    let original = original.clone();
                    bindings.curves.insert(surface_curve.xmt, original);
                    sc_orig_done[si] = true;
                }
            }
        }
        if known
            == [
                bindings.curves.len(),
                bindings.pcurves.len(),
                bindings.pcurve_supports.len(),
                bindings.invalid_pcurves.len(),
            ]
        {
            break;
        }
    }
    bindings.release_invalid_pcurves();
}

#[cfg(test)]
mod tests;

fn parsed_nurbs_cache_key(
    view: &crate::xt::graph::StreamView<'_>,
    host: &XtHost<'_>,
) -> Option<crate::xt::emitted::replay_solves::CompactInputKey> {
    use crate::xt::emitted::replay_solves::{CompactInputKey, KeySink};
    let primary = view.primary.as_ref().filter(|p| p.is_terminated())?;
    let nurbs = primary.nurbs_records();
    let mut key = CompactInputKey::default();
    key.text(host.part_codec)?;
    let layout = host.profile.nurbs();
    key.add(
        [
            cadmpeg_core::decode::u64_from_index(layout.surface_u_periodic),
            cadmpeg_core::decode::u64_from_index(layout.surface_v_periodic),
            cadmpeg_core::decode::u64_from_index(layout.surface_u_degree),
            cadmpeg_core::decode::u64_from_index(layout.surface_v_degree),
            cadmpeg_core::decode::u64_from_index(layout.surface_u_pole_count),
            cadmpeg_core::decode::u64_from_index(layout.surface_v_pole_count),
            cadmpeg_core::decode::u64_from_index(layout.surface_short_probe),
            u64::from(layout.surface_payload_tag),
        ]
        .into_iter(),
    )?;
    for node in nurbs.nodes() {
        let range = node.range();
        let bytes = view.source.get(range.clone())?;
        key.add(
            [
                u64::from(node.kind()),
                u64::from(node.index()),
                cadmpeg_core::decode::u64_from_index(range.start),
                cadmpeg_core::decode::u64_from_index(bytes.len()),
            ]
            .into_iter(),
        )?;
        for chunk in bytes.chunks(8) {
            let mut buf = [0_u8; 8];
            buf[..chunk.len()].copy_from_slice(chunk);
            // endian-exception: reconstructed-scalar
            key.add([u64::from_le_bytes(buf)].into_iter())?;
        }
    }
    Some(key)
}

fn support_uv_validation_memo_key(
    model_index: &cadmpeg_ir::index::ModelIndex<'_>,
    surfaces_by_xmt: &BTreeMap<u32, SurfaceId>,
    charted: &IntersectionCurve,
    fit_tolerance: f64,
    linear_tolerance: f64,
) -> Option<crate::xt::emitted::replay_solves::CompactInputKey> {
    use crate::xt::emitted::replay_solves::{CompactInputKey, KeySink};
    let mut key = CompactInputKey::default();
    key.numbers(&[fit_tolerance, linear_tolerance])?;
    for support_xmt in [
        Some(u32::from(charted.primary_support)),
        charted.secondary_support.map(u32::from),
    ] {
        match support_xmt {
            Some(xmt) => {
                key.add([1].into_iter())?;
                let Some(surface_id) = surfaces_by_xmt.get(&xmt) else {
                    key.add([0].into_iter())?;
                    continue;
                };
                let Some(surface) =
                    model_index.surfaces(surface_id.as_str(), cadmpeg_ir::index::StandardIndex)
                else {
                    key.add([1].into_iter())?;
                    continue;
                };
                key.add([2].into_iter())?;
                key.surface_geometry(&surface.geometry)?;
            }
            None => key.add([0].into_iter())?,
        }
    }
    let points = charted.samples.points();
    key.points(&points)?;
    for lanes in [&charted.support_uv, &charted.ext_support_uv] {
        for lane in lanes {
            match lane {
                Some(lane) => {
                    let slice = lane.as_slice();
                    key.add([1, cadmpeg_core::decode::u64_from_index(slice.len())].into_iter())?;
                    for pair in slice {
                        key.numbers(&pair.get())?;
                    }
                }
                None => key.add([0].into_iter())?,
            }
        }
    }
    Some(key)
}
