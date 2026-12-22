// SPDX-License-Identifier: Apache-2.0
//! Neutral IR projection of one decoded XT node graph.
//!
//! This module emits bodies, regions, shells, faces, loops, coedges, edges,
//! vertices, and their carriers from a host-supplied graph, retains unresolved
//! surface and curve carriers, and builds the unknown records that preserve
//! whole XT streams. The host states its format name for identity minting, the
//! missing-tolerance sentinel, and the record identity scope. Projection
//! reports [`XtProjectIssue`] facts; the host maps each fact to its own loss
//! code and message.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::{
    intersection_curves::IntcurveSupportContext, intersection_curves::IntcurveSupportSide,
    legacy_cache::FitTolerance, pcurve::Pcurve, procedural_curves::ProceduralCurveDefinition,
    procedural_surfaces::ProceduralSurfaceDefinition, surface_curves::SurfaceCurveFamily, Curve,
    CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
    Surface, SurfaceGeometry,
};
use cadmpeg_ir::hash::{sha256, LowerHex};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, Identity, LoopId, PcurveId, PointId,
    ProceduralCurveId, ProceduralSurfaceId, RegionId, ShellId, SurfaceId, UnknownId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, Face, Loop, Point, Region, Shell, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::unknown::part::Cause;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::{AnnotationBuilder, SourceObjectAssociation};
use std::collections::{BTreeMap, BTreeSet, HashMap};

type Lookup<K, V> = HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;
type Membership<K> = std::collections::HashSet<K, cadmpeg_ir::index::FastBuildHasher>;

use super::carrier::geometry_work::GeometryWorkBudget;
use super::carrier::pcurves::{
    attach_tolerant_edge_intersections_with_budget, check_fin_endpoints_with_workers,
    complete_exact_boundary_intersection_pcurves_with_budget_and_workers,
    complete_tolerant_intersection_pcurves_from_serialized_branches_for_stream_with_budget,
    ordered_parameter_range, pcurve_matches_edge_range_with_index_and_budget,
    pcurve_parameter_range, DeferredFinPcurve, EndpointWitnesses, IntersectionEntityStarts,
    IntersectionIncidenceIndex, PcurveEndpointCheck, TransferBudget,
};
use super::carrier::support_uv::{blend_check_reads_incomplete_lane, CompletionLedger};
use super::carrier::SurfaceRefusal;
use super::emitted::evaluate::analytic_surface_foot;
use super::give_up::{PartStream, PendingParts};
use super::identity::{XtAnnotationSite, XtIdScope, XtIdentityKind, XtProfiles, XtScopeRole};
use super::issue::{XtCarrierCensus, XtLoss, XtProjectIssue};
use super::node_kind::NodeKind;
use super::policy::{
    label_for, write_exactness, write_fields, EmittedProjectionHost, XtProjectionSite,
};
use super::topology::{FaceFields, FaceLoopFailure, Graph, Node, OffsetSurface};
use crate::geometry::Refusal;
use left_out::LeftOut;

/// What a FACE does with the loops before a LOOP that is missing, that names no
/// FACE, or that another FACE owns.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChainCutLoops {
    /// The chain is unresolved, and those loops are not stated.
    Drop,
    /// Those loops stay in the partial form.
    Keep,
}

/// Host facts one projection reads.
///
/// The host states its identity and annotation profiles, its projection
/// policy, its container stream handle, and its stream policies.
#[derive(Clone)]
pub(crate) struct XtProjectionHost<'a> {
    /// Identity and annotation profiles every minted record reads.
    pub(crate) profiles: XtProfiles<'a>,
    /// Projection policy every label and exactness write reads.
    pub(crate) projection: &'a dyn EmittedProjectionHost,
    /// Stream handle the host container records name.
    pub(crate) container_stream: StreamHandle,
    /// Whether an edge on an intersection chart states the chart's fit
    /// tolerance, widened to the distance of its vertices from its ends.
    pub(crate) chart_edge_tolerance: bool,
    /// Whether a vertexless ring edge requires a partner FIN that names its
    /// FIN back and has the opposite sense.
    pub(crate) ring_partners: RingPartners,
    /// How a LOOP whose FIN forward links are not all reciprocal is read.
    pub(crate) unpaired_fin_link: super::topology::UnpairedFinLink,
    /// How a boundary-dummy FIN with a null vertex is read
    /// ([`dummy_fin_ring_end`]).
    pub(crate) dummy_fin_end: super::topology::DummyFinEnd,
    /// Whether the decode derives the intersection pcurves and support-UV
    /// lanes that the stream does not store.
    pub(crate) derive_intersection_lanes: bool,
    /// Whether a FACE that names no LOOP and does not cover a whole closed
    /// surface is given up, and whether the faces of a SHELL that reaches no
    /// stored BODY record join the derived hierarchy.
    pub(crate) stored_ownership: bool,
    /// Loops before a missing LOOP, or a LOOP another FACE owns.
    pub(crate) chain_cut_loops: ChainCutLoops,
}

mod left_out;

const EPS_EMIT_CANONICAL_TRIM_RANGE_E6: f64 = 1.0e-6;

/// The relative margin by which the tolerance of an edge that keeps off-chart
/// trim limits exceeds the distance from a vertex to its edge end, so that
/// the distance stays within the tolerance after a metre round trip.
const OFF_CHART_TOLERANCE_MARGIN: f64 = 1.0e-9;

type IntersectionPcurveIndex =
    BTreeMap<(CurveId, SurfaceId), (PcurveGeometry, [f64; 2], Option<FitTolerance>)>;

/// A face whose non-loop fields are decoded, held until its loops resolve so
/// the face is constructed once with its complete boundary.
struct PendingFace {
    xmt: u32,
    id: FaceId,
    shell: ShellId,
    surface: SurfaceId,
    sense: cadmpeg_ir::topology::Sense,
    tolerance: Option<cadmpeg_ir::scalar::PositiveLength>,
}

/// One Parasolid stream offered to topology projection.
pub(crate) struct TopologyStream<'inputs> {
    /// Ordinal of the stream in the caller's stream list.
    pub(crate) stream_index: usize,
    /// Node graph decoded from the stream.
    pub(crate) graph: &'inputs Graph,
    /// Emitted point carriers by XMT identity.
    pub(crate) points: &'inputs BTreeMap<u32, PointId>,
    /// Emitted surface carriers by XMT identity.
    pub(crate) surfaces: &'inputs BTreeMap<u32, SurfaceId>,
    /// The stub id of each carrier record of the stream given up, by XMT.
    pub(crate) refused_carriers: &'inputs BTreeMap<u32, Identity>,
    /// The XMT indices of the records the stream frames, which a projection
    /// that requires stored ownership reads.
    pub(crate) framed: &'inputs BTreeSet<u32>,
    /// Emitted curve carriers by XMT identity.
    pub(crate) curves: &'inputs BTreeMap<u32, CurveId>,
    /// XMT identities of emitted curve carriers whose record sense is negative
    /// and whose node the topology graph does not hold.
    pub(crate) reversed_curves: &'inputs BTreeSet<u32>,
    /// Emitted parameter-space curves by XMT identity.
    pub(crate) pcurves: &'inputs BTreeMap<u32, PcurveId>,
    /// Surface support of each parameter-space curve, by XMT identity.
    pub(crate) pcurve_supports: &'inputs BTreeMap<u32, SurfaceId>,
    /// Trim ranges by curve XMT identity.
    pub(crate) trim_ranges: &'inputs BTreeMap<u32, [f64; 2]>,
    /// The fit tolerance of each intersection chart curve, in millimetres.
    pub(crate) chart_fit_tolerances: &'inputs BTreeMap<CurveId, f64>,
    /// Stream handle the emitted annotations name.
    pub(crate) source_stream: &'inputs cadmpeg_ir::annotations::StreamHandle,
    /// Model entity counts before this stream's topology is emitted.
    pub(crate) intersection_starts: IntersectionEntityStarts,
    /// Count of procedural curves before this stream's topology is emitted.
    pub(crate) procedural_start: usize,
    /// Host facts this projection reads.
    pub(crate) host: &'inputs XtProjectionHost<'inputs>,
}

/// Work and transfer budgets topology projection and its completion passes spend.
pub(crate) struct TopologyBudgets<'inputs> {
    /// Budget for exact-boundary intersection pcurve transfer.
    pub(crate) exact_transfer: &'inputs TransferBudget<'inputs>,
    /// Effective fit tolerances and attempt outcomes of the intersection lanes.
    pub(crate) completion_ledger: &'inputs CompletionLedger,
    /// Geometry work budget for adaptive certification.
    pub(crate) adaptive_geometry: &'inputs GeometryWorkBudget<'inputs>,
    /// Geometry work budget for pcurve completion.
    pub(crate) completion_geometry: &'inputs GeometryWorkBudget<'inputs>,
    /// Parent of the geometry work slice of each FIN pcurve endpoint check.
    pub(crate) fin_pcurve_check: &'inputs GeometryWorkBudget<'inputs>,
    /// Maximum worker threads leased for parallel topology edge projection.
    pub(crate) workers: usize,
}

/// Where topology projection states what it leaves out: the issues the host
/// maps to its losses, and the records of the stream it gives up.
pub(crate) struct TopologyLosses<'losses> {
    /// Projection decisions that omit part of the emitted model.
    pub(crate) issues: &'losses mut Vec<XtProjectIssue>,
    /// The parts of the streams the decode gives up.
    pub(crate) parts: &'losses mut PendingParts,
    /// The stream as its given-up parts name it.
    pub(crate) part_stream: &'losses PartStream,
}

/// The IR vertex of one ring that holds one isolated FIN.
///
/// The isolated FIN's vertex must resolve to a projected VERTEX node.
fn isolated_fin_vertex(
    graph: &Graph,
    ring: &[u32],
    vertices: &BTreeMap<u32, VertexId>,
) -> Option<VertexId> {
    let [fin_xmt] = ring else {
        return None;
    };
    let vertex_xmt = graph.isolated_fin_vertex(*fin_xmt)?;
    vertices.get(&vertex_xmt).cloned()
}

/// The edge, support, pcurve, and endpoint-check interval of one FIN whose
/// check waits for lane completion, and whether its ends missed the edge
/// vertices before completion.
type DeferredFinCandidate = (EdgeId, SurfaceId, PcurveId, Option<[f64; 2]>, bool);

/// The proofs and deferred attachments one stream's topology projection returns.
pub(crate) struct TopologyProjection {
    /// Endpoint witnesses of the admitted intersection pcurves.
    pub(crate) endpoint_witnesses: EndpointWitnesses,
    /// FIN pcurves whose support did not evaluate during projection.
    pub(crate) deferred_fin_pcurves: Vec<DeferredFinPcurve>,
    /// FIN pcurves on curved edges that attach to no coedge.
    pub(crate) rejected_fin_pcurves: usize,
    /// Edges whose trim limits miss their vertices and whose range derives
    /// from the vertices.
    pub(crate) reanchored_edge_intervals: usize,
    /// The count of edges whose trim limits evaluate to the chart points
    /// closest to vertices off an intersection chart, and the largest distance
    /// from such a vertex to its edge end, in millimetres.
    pub(crate) off_chart_edge_intervals: Option<(usize, f64)>,
    /// Edges whose trim limits no reading binds to their curve.
    pub(crate) dropped_edge_intervals: usize,
    /// The body of the hierarchy derived where the stored ownership records
    /// do not link the faces to a body.
    pub(crate) derived_body: Option<BodyId>,
    /// The edges whose tolerance their intersection chart's fit tolerance
    /// raised, with the tolerance each EDGE record states.
    pub(crate) chart_edges: BTreeMap<EdgeId, Option<cadmpeg_ir::scalar::PositiveLength>>,
}

struct PreparedEdge {
    xmt: u32,
    id: EdgeId,
    curve: Option<CurveId>,
    param_range: Option<[f64; 2]>,
    start: VertexId,
    end: VertexId,
    against_source: bool,
    edge_tolerance: Option<cadmpeg_ir::scalar::PositiveLength>,
    stated_tolerance: Option<cadmpeg_ir::scalar::PositiveLength>,
    nurbs_range_job: Option<usize>,
}

struct EdgeRangeJob {
    curve_index: usize,
    endpoints: [Point3; 2],
    tolerances: [Option<f64>; 2],
    cache_fit_tolerance: Option<f64>,
}

/// Emit the bodies, shells, faces, loops, coedges, edges, and vertices of one
/// decoded stream into `ir`, then attach the intersection-derived carriers.
///
/// Projection omits a loop whose ring does not resolve and a face whose boundary
/// does not resolve, reporting each as an [`XtProjectIssue`]. The host maps the
/// returned endpoint witnesses and issues into its own report material.
///
/// # Errors
///
/// Returns [`CodecError`] when an identity leaves the identity grammar, a
/// shared constructor rejects its inputs, or a bounded read refuses to
/// continue.
pub(crate) fn emit_topology(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    topology_stream: &TopologyStream<'_>,
    annotations: &mut AnnotationBuilder,
    intersection_index: &mut IntersectionIncidenceIndex,
    topology_budgets: &TopologyBudgets<'_>,
    topology_losses: TopologyLosses<'_>,
) -> Result<TopologyProjection, CodecError> {
    let TopologyLosses {
        issues: projection_issues,
        parts,
        part_stream,
    } = topology_losses;
    // This scope appends carriers and preserves their identity and construction links.
    let mut procedural_admission =
        cadmpeg_ir::document::procedural::ProceduralAdmission::new(&ir.geometry);

    let &TopologyBudgets {
        exact_transfer: exact_transfer_budget,
        completion_ledger,
        adaptive_geometry: adaptive_geometry_budget,
        completion_geometry: completion_geometry_budget,
        fin_pcurve_check: fin_pcurve_check_budget,
        workers: topology_workers,
    } = topology_budgets;

    let &TopologyStream {
        stream_index,
        graph,
        points,
        surfaces,
        refused_carriers,
        framed,
        curves,
        reversed_curves,
        pcurves,
        pcurve_supports,
        trim_ranges,
        chart_fit_tolerances,
        source_stream,
        intersection_starts,
        procedural_start,
        host,
    } = topology_stream;

    let scope = host
        .profiles
        .identity
        .scope(XtScopeRole::Stream(stream_index))?;
    let kind = |kind| host.profiles.identity.kind(kind);
    let mut left_out = LeftOut::new(
        parts,
        part_stream,
        graph,
        left_out::NamedRecords {
            scope: scope.clone(),
            kinds: [
                kind(XtIdentityKind::Face),
                kind(XtIdentityKind::Loop),
                kind(XtIdentityKind::Edge),
            ],
        },
    );
    let unresolved = |what: String| XtLoss::TopologyRecordUnresolved {
        stream: stream_index,
        what,
    };
    let withheld = |what: String| XtLoss::TopologyShellWithheld {
        stream: stream_index,
        what,
    };
    let left_out_id = |kind: XtIdentityKind, xmt: u32| -> Result<Identity, CodecError> {
        scope.id_from_display_kind::<Identity>(host.profiles.identity.kind(kind), xmt)
    };
    let shape_shells = graph.projected_shells();
    let mut valid_face_xmts = BTreeSet::new();
    for &shell in &shape_shells {
        if let Some(faces) = graph.shell_face_xmts(shell) {
            for face in faces {
                valid_face_xmts.insert(face);
            }
        }
        valid_face_xmts.extend(graph.faces_naming_shell(shell.xmt()));
    }
    // Where no SHELL record names a face, the faces with a null SHELL still
    // state the model; they join the derived hierarchy.
    if valid_face_xmts.is_empty() {
        valid_face_xmts.extend(graph.faces_naming_shell(0));
    }
    let mut face_loop_rings: BTreeMap<u32, Vec<(u32, Vec<u32>)>> = BTreeMap::new();
    let mut face_loop_failures: BTreeMap<u32, FaceLoopFailure> = BTreeMap::new();
    let mut later_cuts: BTreeMap<u32, FaceLoopFailure> = BTreeMap::new();
    for face_xmt in &valid_face_xmts {
        match graph.face_loop_rings_reading(*face_xmt, host.unpaired_fin_link) {
            Ok(rings) => {
                face_loop_rings.insert(*face_xmt, rings);
            }
            Err(failure) => {
                // A LOOP whose ring does not resolve leaves the other loops of
                // its face stated.
                let mut omitted = BTreeSet::new();
                let mut next = failure;
                let mut completed = false;
                while let Some(loop_xmt) = next.ring_loop() {
                    if !omitted.insert(loop_xmt) {
                        break;
                    }
                    match graph.face_loop_rings_omitting(
                        *face_xmt,
                        &omitted,
                        host.unpaired_fin_link,
                    ) {
                        Ok(rings) => {
                            face_loop_rings.insert(*face_xmt, rings);
                            completed = true;
                            break;
                        }
                        Err(again) => next = again,
                    }
                }
                let cut = if host.chain_cut_loops == ChainCutLoops::Keep && !completed {
                    chain_cut(graph, *face_xmt, next)
                } else {
                    None
                };
                if let Some(cut_loop) = cut {
                    let cut_failure = FaceLoopFailure::LoopChainCut {
                        loop_xmt: cut_loop,
                        previous_xmt: graph.loop_chain_predecessor(*face_xmt, cut_loop),
                    };
                    match graph.face_loop_rings_before(
                        *face_xmt,
                        cut_loop,
                        &omitted,
                        host.unpaired_fin_link,
                    ) {
                        Ok(prefix) => {
                            face_loop_rings.insert(*face_xmt, prefix);
                            if omitted.is_empty() {
                                face_loop_failures.insert(*face_xmt, cut_failure);
                            } else {
                                face_loop_failures.insert(*face_xmt, failure);
                                later_cuts.insert(*face_xmt, cut_failure);
                            }
                        }
                        Err(_) => {
                            face_loop_failures.insert(*face_xmt, failure);
                        }
                    }
                } else {
                    face_loop_failures.insert(*face_xmt, failure);
                }
            }
        }
    }
    let mut valid_loop_rings: BTreeMap<u32, &[u32]> = BTreeMap::new();
    for (face_xmt, rings) in &face_loop_rings {
        for (loop_xmt, ring) in rings {
            valid_loop_rings.insert(*loop_xmt, ring.as_slice());
            if graph.ring_forward_link_unpaired(*loop_xmt, ring) {
                projection_issues.push(XtProjectIssue::FinForwardLinkUnpaired {
                    stream: stream_index,
                    loop_xmt: *loop_xmt,
                    face_xmt: *face_xmt,
                });
            }
        }
    }
    let mut valid_fin_xmts = BTreeSet::new();
    for ring in valid_loop_rings.values() {
        for fin in *ring {
            valid_fin_xmts.insert(*fin);
        }
    }
    let mut valid_edge_xmts = BTreeSet::new();
    let mut valid_vertex_xmts = BTreeSet::new();
    for xmt in &valid_fin_xmts {
        let fields = graph.fin_fields_of(*xmt);
        if let Some(edge) = fields.and_then(|fields| fields.edge.map(u32::from)) {
            valid_edge_xmts.insert(edge);
        }
        {
            let partner_vertex = fields
                .filter(|fields| fields.other.is_some_and(|target| u32::from(target) > 1))
                .and_then(|fields| graph.fin_fields_of(u32::from(fields.other?)))
                .and_then(|fields| fields.vertex.map(u32::from));
            let vertex_loop_vertex = graph
                .vertex_loop_fin_fields_of(*xmt)
                .and_then(|fields| fields.vertex.map(u32::from));
            for vertex in [
                fields.and_then(|fields| fields.vertex.map(u32::from)),
                partner_vertex,
                vertex_loop_vertex,
            ]
            .into_iter()
            .flatten()
            .filter(|vertex| *vertex > 1)
            {
                valid_vertex_xmts.insert(vertex);
            }
        }
    }
    let mut faces_by_shell: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    let stored_ownership = host.stored_ownership;
    let loop_named_faces = if stored_ownership {
        graph.loop_named_faces()
    } else {
        BTreeSet::new()
    };
    let surface_geometries: Lookup<&SurfaceId, &SurfaceGeometry> = ir
        .geometry
        .surfaces
        .iter()
        .filter(|_| stored_ownership)
        .map(|surface| (&surface.id, &surface.geometry))
        .collect();
    let mut loopless_faces = Vec::new();
    for face in graph
        .of_kind(NodeKind::Face)
        .filter(|face| valid_face_xmts.contains(&face.xmt()))
    {
        let Some(face_fields) = face.face_fields() else {
            continue;
        };
        let Some(shell) = face_fields.shell.map(u32::from) else {
            continue;
        };
        let Some(surface) = face_fields
            .surface
            .and_then(|surface| surfaces.get(&u32::from(surface)))
        else {
            continue;
        };
        // A face on a stored carrier that the decode does not type keeps its
        // topology: nothing says that the carrier has a boundary.
        let untyped_stored = face_fields.surface.is_some_and(|xmt| {
            framed.contains(&u32::from(xmt))
                && surface_geometries.get(surface).is_some_and(|geometry| {
                    matches!(
                        geometry,
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
                    )
                })
        });
        if stored_ownership
            && face_fields.loop_xmt.is_none()
            && !untyped_stored
            && (loop_named_faces.contains(&face.xmt())
                || !surface_geometries
                    .get(surface)
                    .is_some_and(|geometry| loopless_whole_surface(geometry)))
        {
            loopless_faces.push(face);
            continue;
        }
        faces_by_shell.entry(shell).or_default().push(face.xmt());
    }
    for face in loopless_faces {
        valid_face_xmts.remove(&face.xmt());
        left_out.give_up(
            NodeKind::Face,
            face,
            unresolved(format!(
                "FACE {} names no loop and does not cover a whole closed surface",
                face.xmt()
            )),
        )?;
    }
    let mut admitted_shells = Vec::new();
    let mut shape_bodies = BTreeSet::new();
    let mut given_up_shells = BTreeMap::new();
    for &shell in &shape_shells {
        let body = graph.shell_owner_body(shell);
        shape_bodies.extend(body);
        if faces_by_shell.contains_key(&shell.xmt())
            || graph
                .shell_face_xmts(shell)
                .is_some_and(|faces| !faces.is_empty())
        {
            admitted_shells.push(shell);
        } else {
            let id = left_out.give_up(
                NodeKind::Shell,
                shell,
                withheld(format!(
                    "SHELL {} is withheld: no FACE of the shell is admitted",
                    shell.xmt()
                )),
            )?;
            if let Some(body) = body {
                given_up_shells.entry(body).or_insert(id);
            }
        }
    }
    let derived = !faces_by_shell.is_empty()
        && !faces_link_to_bodies(graph, &faces_by_shell, stored_ownership);
    if derived {
        admitted_shells.clear();
        shape_bodies.clear();
    }
    let mut first_body_shells = BTreeMap::new();
    for &shell in &admitted_shells {
        if let Some(body) = graph.shell_owner_body(shell) {
            first_body_shells.entry(body).or_insert(shell);
        }
    }
    let mut bodies: BTreeMap<u32, BodyId> = BTreeMap::new();
    for (body_xmt, shell) in first_body_shells {
        let id: BodyId = scope
            .id_from_display_kind(host.profiles.identity.kind(XtIdentityKind::Body), body_xmt)?;
        if let Some(node) = graph.get(NodeKind::Body, body_xmt) {
            annotate_node(
                annotations,
                &id,
                source_stream,
                node,
                label_for(host.projection, XtProjectionSite::Body, "BODY"),
            );
            let unprojected = graph.body_unprojected_fields(body_xmt);
            if !unprojected.is_empty() {
                projection_issues.push(XtProjectIssue::BodyFieldsUnprojected {
                    stream: stream_index,
                    body_xmt,
                    fields: unprojected.to_vec(),
                });
            }
            let parts = graph.body_child_parts(body_xmt);
            if !parts.is_empty() {
                projection_issues.push(XtProjectIssue::BodyChildPartsAssumed {
                    stream: stream_index,
                    body_xmt,
                    parts: parts.to_vec(),
                });
            }
        } else {
            annotations.note(
                &id,
                source_stream,
                cadmpeg_core::decode::u64_from_index(shell.pos()),
                Some(
                    host.profiles
                        .annotation
                        .label(XtAnnotationSite::UnresolvedBodyReference),
                ),
            );
            write_exactness(
                annotations,
                host.projection,
                XtProjectionSite::UnresolvedBody,
                &id,
            );
        }
        bodies.insert(body_xmt, id.clone());

        ir.geometry.bodies.push(Body {
            id,
            kind: cadmpeg_ir::topology::BodyKind::Solid,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        });
    }

    // Each region with its owner and its position in the region arena.
    let mut regions: BTreeMap<u32, (RegionId, BodyId, usize)> = BTreeMap::new();
    let mut shells: BTreeMap<u32, ShellId> = BTreeMap::new();
    let mut hierarchy_shells: Vec<HierarchyShell> = Vec::new();
    for &node in &admitted_shells {
        let mut withhold = |reason: String| {
            let id = left_out.give_up(
                NodeKind::Shell,
                node,
                withheld(format!("SHELL {} is withheld: {reason}", node.xmt())),
            )?;
            if let Some(body) = node.shell_fields().and_then(|fields| fields.body) {
                given_up_shells.entry(u32::from(body)).or_insert(id);
            }
            Ok::<_, CodecError>(())
        };
        let Some(fields) = node.shell_fields() else {
            withhold("its fields do not decode".to_owned())?;
            continue;
        };
        let Some(body_ref) = graph
            .shell_owner_body(node)
            .and_then(|target| bodies.get(&target))
        else {
            withhold("it names no BODY".to_owned())?;
            continue;
        };
        let body: BodyId = body_ref.clone();
        let Some(region_xmt) = fields.region.map(u32::from) else {
            withhold("it names no REGION".to_owned())?;
            continue;
        };
        let (region_id, region_index) =
            if let Some((region, owner, index)) = regions.get(&region_xmt) {
                if owner != &body {
                    withhold(format!("its REGION {region_xmt} belongs to {owner}"))?;
                    continue;
                }
                (region.clone(), *index)
            } else {
                let region: RegionId = scope.id_from_display_kind(
                    host.profiles.identity.kind(XtIdentityKind::Region),
                    region_xmt,
                )?;
                if let Some(region_node) = graph.get(NodeKind::Region, region_xmt) {
                    annotate_node(
                        annotations,
                        &region,
                        source_stream,
                        region_node,
                        label_for(host.projection, XtProjectionSite::Region, "REGION"),
                    );
                } else {
                    annotations.note(
                        &region,
                        source_stream,
                        cadmpeg_core::decode::u64_from_index(node.pos()),
                        Some(
                            host.profiles
                                .annotation
                                .label(XtAnnotationSite::UnresolvedRegionReference),
                        ),
                    );
                    write_exactness(
                        annotations,
                        host.projection,
                        XtProjectionSite::UnresolvedRegion,
                        &region,
                    );
                }
                write_fields(
                    annotations,
                    host.projection,
                    XtProjectionSite::Region,
                    &region,
                )?;

                let index = ir.geometry.regions.len();
                ir.geometry
                    .regions
                    .push(Region::new(region.clone(), body.clone(), Vec::new()));
                regions.insert(region_xmt, (region.clone(), body.clone(), index));
                (region, index)
            };
        let shell_id: ShellId = scope.id_from_display_kind(
            host.profiles.identity.kind(XtIdentityKind::Shell),
            node.xmt(),
        )?;
        annotate_node(
            annotations,
            &shell_id,
            source_stream,
            node,
            label_for(host.projection, XtProjectionSite::Shell, "SHELL"),
        );
        let mut shell_faces = Vec::new();
        for &face_xmt in faces_by_shell.get(&node.xmt()).into_iter().flatten() {
            shell_faces.push(scope.id_from_display_kind::<FaceId>(
                host.profiles.identity.kind(XtIdentityKind::Face),
                face_xmt,
            )?);
        }
        ir.geometry
            .shells
            .push(Shell::new(shell_id.clone(), region_id));
        ir.geometry.regions[region_index].push_shell(shell_id.clone());
        hierarchy_shells.push((
            shell_id.clone(),
            node.xmt().to_string(),
            graph.shell_face_xmts(node).unwrap_or_default(),
        ));
        shells.insert(node.xmt(), shell_id);
    }
    let derived_body = if derived {
        Some(emit_derived_hierarchy(
            ir,
            annotations,
            (&scope, host),
            (&shape_shells, &faces_by_shell),
            (&mut shells, &mut hierarchy_shells),
            graph,
        )?)
    } else {
        None
    };
    let mut shell_owners = BTreeSet::new();
    for region in ir
        .geometry
        .regions
        .iter()
        .filter(|region| region.stated_shells().next().is_some())
    {
        shell_owners.insert(region.body.clone());
    }
    let mut withheld_bodies = BTreeSet::new();
    for body_xmt in shape_bodies {
        let body = bodies.get(&body_xmt);
        if body.is_some_and(|body| shell_owners.contains(body)) {
            continue;
        }
        let what = format!("BODY {body_xmt} is withheld: no SHELL of the body is emitted");
        if let Some(shell) = given_up_shells.get(&body_xmt) {
            let body: Option<Identity> = match body {
                Some(body) => Some(Identity::from(body.clone())),
                None => graph
                    .get(NodeKind::Body, body_xmt)
                    .map(|_| left_out_id(XtIdentityKind::Body, body_xmt))
                    .transpose()?,
            };
            match body {
                Some(body) => left_out.drop_with((NodeKind::Body, body_xmt), body, shell),
                None => projection_issues.push(XtProjectIssue::BodyWithheld {
                    stream: stream_index,
                    body_xmt,
                }),
            }
        } else if let Some(node) = graph.get(NodeKind::Body, body_xmt) {
            left_out.give_up(NodeKind::Body, node, withheld(what))?;
        } else {
            projection_issues.push(XtProjectIssue::BodyWithheld {
                stream: stream_index,
                body_xmt,
            });
        }
        withheld_bodies.extend(body.cloned());
    }
    ir.geometry
        .bodies
        .retain(|body| !withheld_bodies.contains(&body.id));
    let mut point_positions: Lookup<PointId, Point3> = Lookup::default();
    for point in &ir.geometry.points {
        if !point_positions.contains_key(&point.id) {
            point_positions.insert(point.id.clone(), point.position().get());
        }
    }
    let mut vertices: BTreeMap<u32, VertexId> = BTreeMap::new();
    let mut vertex_positions: Lookup<VertexId, (Point3, Option<f64>)> = Lookup::default();
    for node in graph
        .of_kind(NodeKind::Vertex)
        .filter(|node| valid_vertex_xmts.contains(&node.xmt()))
    {
        let resolved = node.vertex_fields().and_then(|fields| {
            let point_ref = fields
                .point
                .and_then(|target| points.get(&u32::from(target)))?;
            let point_position = point_positions.get(point_ref).copied()?;
            Some((fields, point_ref, point_position))
        });
        let Some((fields, point_ref, point_position)) = resolved else {
            left_out.drop_with_or_give_up(
                (NodeKind::Vertex, node),
                left_out_id(XtIdentityKind::Vertex, node.xmt())?,
                vertex_point_key(node),
                || unresolved(format!("VERTEX {} has no resolved POINT", node.xmt())),
            )?;
            continue;
        };
        let tolerance = decoded_tolerance(fields.tolerance());
        let vertex: VertexId = scope.id_from_display_kind(
            host.profiles.identity.kind(XtIdentityKind::Vertex),
            node.xmt(),
        )?;
        annotate_node(
            annotations,
            &vertex,
            source_stream,
            node,
            host.profiles.annotation.label(XtAnnotationSite::Vertex),
        );
        if tolerance.is_some() {
            write_fields(
                annotations,
                host.projection,
                XtProjectionSite::Vertex,
                &vertex,
            )?;
        }

        ir.geometry.vertices.push(Vertex {
            id: vertex.clone(),
            point: point_ref.clone(),
            tolerance,
        });
        vertices.insert(node.xmt(), vertex.clone());
        vertex_positions.insert(
            vertex,
            (
                point_position,
                tolerance.map(cadmpeg_ir::scalar::PositiveLength::get),
            ),
        );
    }
    let mut pcurve_indices: Lookup<PcurveId, usize> = Lookup::default();
    for (index, pcurve) in ir.geometry.pcurves.iter().enumerate() {
        pcurve_indices.insert(pcurve.id.clone(), index);
    }
    let mut curve_indices: Lookup<CurveId, usize> = Lookup::default();
    for (index, curve) in ir.geometry.curves.iter().enumerate() {
        if !curve_indices.contains_key(&curve.id) {
            curve_indices.insert(curve.id.clone(), index);
        }
    }
    let mut procedural_owners: Lookup<&ProceduralCurveId, (usize, &CurveId)> = Lookup::default();
    for curve in &ir.geometry.curves {
        if let Some(construction) = curve.geometry.procedural_construction() {
            procedural_owners
                .entry(construction)
                .and_modify(|(count, _)| *count += 1)
                .or_insert((1, &curve.id));
        }
    }
    let mut procedural_curve_ids: Membership<CurveId> = Membership::default();
    let mut curve_cache_tolerances: Lookup<CurveId, f64> = Lookup::default();
    for procedural in &ir.geometry.procedural_curves {
        if let Some((1, owner)) = procedural_owners.get(&procedural.id) {
            procedural_curve_ids.insert((*owner).clone());
            if let Some(tolerance) = procedural.cache_fit_tolerance() {
                curve_cache_tolerances.insert((*owner).clone(), tolerance.get());
            }
        }
    }
    let mut curve_point_cache = CurvePointCache::default();
    // A vertex that projection builds for a record it may later leave out,
    // with that record.
    let mut vertex_needs: BTreeMap<VertexId, (NodeKind, u32)> = BTreeMap::new();
    let mut reanchored_edge_intervals = 0_usize;
    let mut off_chart_edge_intervals: Option<(usize, f64)> = None;
    let mut chart_edges = BTreeMap::new();
    let mut dropped_edge_intervals = 0_usize;
    let mut edges: BTreeMap<u32, EdgeId> = BTreeMap::new();
    let mut edges_against_source: BTreeSet<u32> = BTreeSet::new();
    let mut prepared_edges = Vec::new();
    let mut range_jobs = Vec::new();
    // Resolve lifts against the source carriers before adding synthetic edge curves.
    let mut ring_vertices = None;
    let mut first_fins = None;
    let source_index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let mut edge_inputs = Vec::new();
    for node in graph
        .of_kind(NodeKind::Edge)
        .filter(|node| valid_edge_xmts.contains(&node.xmt()))
    {
        let Some(fields) = node.edge_fields() else {
            left_out.give_up(
                NodeKind::Edge,
                node,
                unresolved(format!("EDGE {} has fields that do not decode", node.xmt())),
            )?;
            continue;
        };
        let edge_id = left_out_id(XtIdentityKind::Edge, node.xmt())?;
        // An EDGE with a null FIN reference is read through the first FIN
        // that names it.
        let fin = graph.get_target(NodeKind::Fin, fields.fin).or_else(|| {
            fields
                .fin
                .is_none_or(|target| u32::from(target) <= 1)
                .then(|| {
                    first_fins
                        .get_or_insert_with(|| {
                            let mut first = BTreeMap::new();
                            for fin in graph.of_kind(NodeKind::Fin) {
                                if let Some(edge) = graph
                                    .fin_fields_of(fin.xmt())
                                    .and_then(|fields| fields.edge)
                                {
                                    first.entry(u32::from(edge)).or_insert(fin);
                                }
                            }
                            first
                        })
                        .get(&node.xmt())
                        .copied()
                })
                .flatten()
        });
        let Some(fin) = fin else {
            left_out.drop_with_or_give_up(
                (NodeKind::Edge, node),
                edge_id,
                fields.fin.map(|target| (NodeKind::Fin, u32::from(target))),
                || unresolved(format!("EDGE {} names no FIN record", node.xmt())),
            )?;
            continue;
        };
        let Some(fin_fields) = graph.fin_fields_of(fin.xmt()) else {
            left_out.give_up(
                NodeKind::Edge,
                node,
                unresolved(format!(
                    "EDGE {} names FIN {} whose fields do not decode",
                    node.xmt(),
                    fin.xmt()
                )),
            )?;
            continue;
        };
        let curve_xmt = fields
            .curve
            .map(u32::from)
            .filter(|xmt| *xmt > 1)
            .or_else(|| {
                edge_fin_curve_xmt(graph, fin.xmt(), |xmt| {
                    curves.contains_key(&xmt) || pcurves.contains_key(&xmt)
                })
            });
        let curve = curve_xmt.and_then(|xmt| curves.get(&xmt)).cloned();
        let param_range = curve_xmt.and_then(|xmt| trim_ranges.get(&xmt)).copied();
        let closed_edge = graph.closed_null_fin_edge(fin.xmt());
        // A closed edge whose vertex is unresolved takes a synthesized one,
        // unless the edge is refused as a ring.
        let synthesizes_start = closed_edge
            && match fin_fields.vertex {
                Some(target) => !vertices.contains_key(&u32::from(target)),
                None => {
                    host.ring_partners == RingPartners::Optional
                        || ring_partner_refusal(graph, fin.xmt(), &fin_fields).is_none()
                }
            };
        let mut procedural_start = None;
        let trim_unbound = curve.is_some()
            && param_range.is_none()
            && curve_xmt.is_some_and(|xmt| graph.get(NodeKind::TrimmedCurve, xmt).is_some());
        let (pole, lifted) = if curve.is_none() {
            let lifted = (|| -> Result<Option<_>, CodecError> {
                let Some(xmt) = curve_xmt else {
                    return Ok(None);
                };
                let Some(pcurve_id) = pcurves.get(&xmt) else {
                    return Ok(None);
                };
                let Some(pcurve_index) = pcurve_indices.get(pcurve_id) else {
                    return Ok(None);
                };
                let Some(pcurve) = ir.geometry.pcurves.get(*pcurve_index) else {
                    return Ok(None);
                };
                let Some(surface_ref) = pcurve_supports.get(&xmt) else {
                    return Ok(None);
                };
                let surface = surface_ref.clone();
                let parameter_range = pcurve
                    .parameter_range()
                    .map(cadmpeg_ir::units::FiniteVector::get)
                    .or(param_range)
                    .or_else(|| pcurve_parameter_range(&pcurve.geometry));
                let Some(parameter_range) = parameter_range.and_then(ordered_parameter_range)
                else {
                    return Ok(None);
                };
                Ok(Some((
                    surface,
                    pcurve.geometry.clone(),
                    parameter_range,
                    pcurve.fit_tolerance(),
                )))
            })()?;
            let pole = lifted.as_ref().and_then(|(surface, pcurve, _, _)| {
                let surface =
                    source_index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex)?;
                let pole = sphere_pole_of_pcurve(&surface.geometry, pcurve)?;
                let vertex = fin_fields
                    .vertex
                    .and_then(|target| vertices.get(&u32::from(target)))
                    .and_then(|vertex| vertex_positions.get(vertex));
                match vertex {
                    Some((position, tolerance)) => {
                        let allowance = [
                            decoded_tolerance(fields.tolerance())
                                .map(cadmpeg_ir::scalar::PositiveLength::get),
                            *tolerance,
                        ]
                        .into_iter()
                        .flatten()
                        .fold(POLE_VERTEX_RESOLUTION_MM, f64::max);
                        (Point3::distance(*position, pole) <= allowance).then_some(*position)
                    }
                    None => Some(pole),
                }
            });
            if pole.and_then(FinitePoint3::new).is_none() && closed_edge {
                if let Some((surface, pcurve, range, _)) = &lifted {
                    procedural_start = surface_curve_point(
                        &source_index,
                        surface,
                        pcurve,
                        range[0],
                        adaptive_geometry_budget,
                    )?;
                    if procedural_start.is_none() && synthesizes_start {
                        procedural_start = lifted_curve_start(
                            &source_index,
                            surface,
                            pcurve,
                            range[0],
                            &GeometryWorkBudget::from_context(
                                adaptive_geometry_budget.ctx,
                                MAX_CLOSED_EDGE_VERTEX_WORK,
                            ),
                        )?;
                    }
                }
            }
            (pole, lifted)
        } else {
            if let Some((curve, construction)) = curve
                .as_ref()
                .filter(|_| synthesizes_start)
                .and_then(|curve| {
                    let index = *curve_indices.get(curve)?;
                    match &ir.geometry.curves[index].geometry {
                        CurveGeometry::Procedural {
                            construction,
                            cache: None,
                        } => Some((curve, construction)),
                        _ => None,
                    }
                })
            {
                procedural_start = surface_curve_start(
                    &source_index,
                    curve,
                    construction,
                    &GeometryWorkBudget::from_context(
                        adaptive_geometry_budget.ctx,
                        MAX_CLOSED_EDGE_VERTEX_WORK,
                    ),
                )?;
            }
            (None, None)
        };
        edge_inputs.push((
            node,
            fields,
            edge_id,
            fin,
            fin_fields,
            curve,
            param_range,
            closed_edge,
            procedural_start,
            trim_unbound,
            pole,
            lifted,
        ));
    }
    drop(source_index);
    for (
        node,
        fields,
        edge_id,
        fin,
        fin_fields,
        mut curve,
        mut param_range,
        closed_edge,
        procedural_start,
        trim_unbound,
        pole,
        lifted,
    ) in edge_inputs
    {
        if curve.is_none() {
            if let Some(point) = pole.and_then(FinitePoint3::new) {
                let carrier: CurveId = scope.id_from_display_kind(
                    host.profiles
                        .identity
                        .kind(XtIdentityKind::EdgeParametricCurve),
                    node.xmt(),
                )?;
                annotations.note(
                    &carrier,
                    source_stream,
                    cadmpeg_core::decode::u64_from_index(node.pos()),
                    Some(
                        host.profiles
                            .annotation
                            .label(XtAnnotationSite::DegenerateCurve),
                    ),
                );
                write_fields(
                    annotations,
                    host.projection,
                    XtProjectionSite::EdgeParametricCurve,
                    &carrier,
                )?;
                ir.geometry.curves.push(Curve {
                    parameter_range: None,
                    id: carrier.clone(),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
                        cadmpeg_ir::geometry::analytic::DegenerateCurve::new(point),
                    )),
                    source_object: None,
                });
                curve_indices.insert(carrier.clone(), ir.geometry.curves.len() - 1);
                curve = Some(carrier);
                param_range = None;
            } else if let Some((surface, pcurve, parameter_range, _fit_tolerance)) = lifted {
                let carrier: CurveId = scope.id_from_display_kind(
                    host.profiles
                        .identity
                        .kind(XtIdentityKind::EdgeParametricCurve),
                    node.xmt(),
                )?;
                let construction: ProceduralCurveId = scope.id_from_display_kind(
                    host.profiles
                        .identity
                        .kind(XtIdentityKind::EdgeParametricConstruction),
                    node.xmt(),
                )?;
                annotations.note(
                    &carrier,
                    source_stream,
                    cadmpeg_core::decode::u64_from_index(node.pos()),
                    Some(
                        host.profiles
                            .annotation
                            .label(XtAnnotationSite::ParametricSurfaceCurve),
                    ),
                );
                write_fields(
                    annotations,
                    host.projection,
                    XtProjectionSite::EdgeParametricCurve,
                    &carrier,
                )?;

                ir.geometry.curves.push(Curve {
                    parameter_range: None,
                    id: carrier.clone(),
                    geometry: CurveGeometry::Procedural {
                        construction: construction.clone(),
                        cache: None,
                    },
                    source_object: None,
                });
                curve_indices.insert(carrier.clone(), ir.geometry.curves.len() - 1);

                let _attached = procedural_admission.add_curve(
                    &mut ir.geometry,
                    &carrier.clone(),
                    ProceduralCurve::new(
                        construction,
                        ProceduralCurveDefinition::SurfaceCurve {
                            family: SurfaceCurveFamily::Parametric {
                                context: IntcurveSupportContext::without_discontinuities(
                                    [
                                        IntcurveSupportSide {
                                            surface: Some(surface),
                                            pcurve: Some(pcurve.into()),
                                        },
                                        IntcurveSupportSide {
                                            surface: None,
                                            pcurve: None,
                                        },
                                    ],
                                    parameter_range,
                                )
                                .map_err(CodecError::malformed)?,
                                tail: None,
                            },
                            fit_tolerance: None,
                        },
                    ),
                )?;
                curve = Some(carrier);
                param_range = None;
            }
        }
        if closed_edge && fin_fields.vertex.is_none() {
            let geometry = curve
                .as_ref()
                .and_then(|curve| curve_indices.get(curve))
                .map(|&index| &ir.geometry.curves[index].geometry);
            if let Some(refusal) = ring_edge_refusal(
                graph,
                fin.xmt(),
                &fin_fields,
                geometry,
                param_range,
                host.ring_partners,
            ) {
                left_out.give_up(
                    NodeKind::Edge,
                    node,
                    unresolved(format!("ring EDGE {} {refusal}", node.xmt())),
                )?;
                continue;
            }
        }
        let start = fin_fields
            .vertex
            .and_then(|target| vertices.get(&u32::from(target)))
            .cloned()
            .or_else(|| {
                (host.dummy_fin_end == super::topology::DummyFinEnd::VertexFinRing && !closed_edge)
                    .then(|| dummy_fin_ring_end(graph, &mut ring_vertices, fin.xmt(), &fin_fields))
                    .flatten()
                    .and_then(|vertex| vertices.get(&vertex))
                    .cloned()
            });
        let synthesized_start = start.is_none() && closed_edge;
        let start = if start.is_some() || !closed_edge {
            start
        } else {
            let tolerance = decoded_tolerance(fields.tolerance());
            let position = match curve.as_ref().and_then(|curve| {
                curve_indices
                    .get(curve)
                    .map(|&index| (curve, &ir.geometry.curves[index].geometry))
            }) {
                Some((_, CurveGeometry::Procedural { cache: None, .. })) | None => procedural_start,
                Some((curve, geometry)) => closed_edge_curve_point(
                    curve,
                    geometry,
                    param_range,
                    &mut curve_point_cache,
                    adaptive_geometry_budget,
                )?,
            };
            match position {
                Some(position) => {
                    let vertex = synthesize_closed_edge_vertex(
                        ir,
                        annotations,
                        &ClosedEdge {
                            scope: &scope,
                            profiles: host.profiles,
                            projection: host.projection,
                            edge: node,
                            position,
                            source_stream,
                            tolerance,
                        },
                    )?;
                    vertex_positions.insert(
                        vertex.clone(),
                        (
                            position.get(),
                            tolerance.map(cadmpeg_ir::scalar::PositiveLength::get),
                        ),
                    );
                    Some(vertex)
                }
                None => None,
            }
        };
        let Some(start) = start else {
            left_out.drop_with_or_give_up(
                (NodeKind::Edge, node),
                edge_id,
                fin_fields
                    .vertex
                    .map(|target| (NodeKind::Vertex, u32::from(target))),
                || unresolved(format!("EDGE {} has no resolved start VERTEX", node.xmt())),
            )?;
            continue;
        };
        if synthesized_start {
            vertex_needs.insert(start.clone(), (NodeKind::Edge, node.xmt()));
        }
        let end_fin = fin_fields
            .other
            .filter(|target| u32::from(*target) > 1)
            .or(fin_fields.backward);
        let Some(end_fields) = end_fin
            .map(u32::from)
            .and_then(|xmt| graph.fin_fields_of(xmt))
        else {
            left_out.drop_with_or_give_up(
                (NodeKind::Edge, node),
                edge_id,
                end_fin.map(|target| (NodeKind::Fin, u32::from(target))),
                || unresolved(format!("EDGE {} names no resolved end FIN", node.xmt())),
            )?;
            continue;
        };
        let mut end = end_fields
            .vertex
            .and_then(|target| vertices.get(&u32::from(target)))
            .cloned();
        if end.is_none()
            && end_fields.vertex.is_none()
            && (closed_edge || (end_fields.forward == end_fin && end_fields.backward == end_fin))
        {
            // A partnered closed FIN repeats the null vertex and closes its own
            // forward/backward links. Its endpoint is the same analytic point
            // as the current FIN's synthesized start, even when `end_fin` is a
            // distinct radial partner record. The loopless partner FIN of a
            // closed laminar edge states null links.
            end = Some(start.clone());
        }
        let Some(end) = end else {
            left_out.drop_with_or_give_up(
                (NodeKind::Edge, node),
                edge_id,
                end_fields
                    .vertex
                    .map(|target| (NodeKind::Vertex, u32::from(target))),
                || unresolved(format!("EDGE {} has no resolved end VERTEX", node.xmt())),
            )?;
            continue;
        };
        // FIN.vertex closes its FIN: `start` is where EDGE.fin ends and `end`
        // is where it begins. The IR edge runs along its curve.
        let curve_forward = fields
            .curve
            .filter(|target| u32::from(*target) > 1)
            .map(u32::from)
            .and_then(|target| curve_sense(graph, reversed_curves, target))
            != Some(cadmpeg_ir::topology::Sense::Reversed);
        let (mut start, mut end) =
            if (fin_fields.sense == cadmpeg_ir::topology::Sense::Forward) == curve_forward {
                (end, start)
            } else {
                (start, end)
            };
        let mut against_source = !curve_forward;
        let id: EdgeId = scope.id_from_display_kind(
            host.profiles.identity.kind(XtIdentityKind::Edge),
            node.xmt(),
        )?;
        annotate_node(
            annotations,
            &id,
            source_stream,
            node,
            label_for(host.projection, XtProjectionSite::Edge, "EDGE"),
        );
        if decoded_tolerance(fields.tolerance()).is_some() {
            write_fields(annotations, host.projection, XtProjectionSite::Edge, &id)?;
        }
        let domain_range = curve.as_ref().and_then(|carrier| {
            let index = curve_indices.get(carrier).copied()?;
            let curve = ir.geometry.curves.get(index)?;
            curve
                .parameter_range
                .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
                .or_else(|| match curve.geometry.solved() {
                    Some(SolvedCurveGeometry::Nurbs(nurbs)) if !nurbs.periodic() => {
                        cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)
                            .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
                    }
                    _ => None,
                })
        });
        let mut edge_tolerance = decoded_tolerance(fields.tolerance());
        let range_from_domain = param_range.is_none();
        let trim_stated = !range_from_domain || trim_unbound;
        if let (Some(carrier), Some(range)) = (&curve, param_range.or(domain_range)) {
            let oriented = if let Some((
                curve_index,
                (start_position, start_tolerance),
                (end_position, end_tolerance),
            )) = curve_indices
                .get(carrier)
                .copied()
                .zip(vertex_positions.get(&start).copied())
                .zip(vertex_positions.get(&end).copied())
                .map(|((curve_index, start), end)| (curve_index, start, end))
            {
                let edge_geometry_range = EdgeGeometryRange {
                    geometry: &ir.geometry.curves[curve_index].geometry,
                    curve: carrier,
                    range,
                    start_position,
                    start_tolerance,
                    end_position,
                    end_tolerance,
                    edge_tolerance: decoded_tolerance(fields.tolerance())
                        .map(cadmpeg_ir::scalar::PositiveLength::get),
                    cache_fit_tolerance: curve_cache_tolerances.get(carrier).copied(),
                    document_tolerance: ir.tolerances.linear.get(),
                    procedural_curve: procedural_curve_ids.contains(carrier),
                };
                match orient_edge_range_with_budget(
                    &edge_geometry_range,
                    domain_range,
                    range_from_domain,
                    &mut curve_point_cache,
                    adaptive_geometry_budget,
                )? {
                    None if !range_from_domain => off_chart_edge_range_with_budget(
                        ir,
                        &edge_geometry_range,
                        &mut curve_point_cache,
                        adaptive_geometry_budget,
                    )?,
                    read => read,
                }
            } else {
                None
            };
            match oriented {
                Some(((oriented, reverse_edge), reading)) => {
                    param_range =
                        (reverse_edge || reading != EdgeRangeReading::Domain).then_some(oriented);
                    if reading == EdgeRangeReading::Vertices {
                        annotations.derived(&id, "carrier.param_range")?;
                    }
                    match reading {
                        EdgeRangeReading::OffChart(gap) => {
                            let (count, largest) = off_chart_edge_intervals.get_or_insert((0, 0.0));
                            *count += 1;
                            *largest = largest.max(gap);
                            let bound = gap * (1.0 + OFF_CHART_TOLERANCE_MARGIN);
                            if edge_tolerance.is_none_or(|stated| stated.get() < bound) {
                                edge_tolerance = cadmpeg_ir::scalar::PositiveLength::new(bound);
                                annotations.derived(&id, "tolerance")?;
                            }
                        }
                        EdgeRangeReading::Domain | EdgeRangeReading::Vertices if trim_stated => {
                            reanchored_edge_intervals += 1;
                        }
                        _ => {}
                    }
                    if reverse_edge {
                        std::mem::swap(&mut start, &mut end);
                        against_source = !against_source;
                    }
                }
                None => {
                    if trim_stated {
                        dropped_edge_intervals += 1;
                    }
                    param_range = None;
                }
            }
        } else if trim_unbound {
            dropped_edge_intervals += 1;
        }

        // A vertexless ring EDGE traverses the closed domain of its B-curve
        // once (`parasolid.md` §5.3).
        if param_range.is_none() && synthesized_start {
            let domain = curve
                .as_ref()
                .and_then(|carrier| curve_indices.get(carrier))
                .and_then(|&index| ring_bcurve_domain(&ir.geometry.curves[index].geometry));
            if let Some(domain) = domain {
                param_range = Some(domain);
                annotations.derived(&id, "carrier.param_range")?;
            }
        }
        let mut nurbs_range_job = None;
        if param_range.is_none() {
            if let Some((curve_index, &(start_pos, start_tol), &(end_pos, end_tol))) = curve
                .as_ref()
                .and_then(|carrier| curve_indices.get(carrier).copied())
                .zip(vertex_positions.get(&start))
                .zip(vertex_positions.get(&end))
                .map(|((curve_index, start), end)| (curve_index, start, end))
            {
                if let Some(SolvedCurveGeometry::Nurbs(nurbs)) =
                    ir.geometry.curves[curve_index].geometry.solved()
                {
                    if !nurbs.periodic() {
                        let job_idx = range_jobs.len();
                        range_jobs.push(EdgeRangeJob {
                            curve_index,
                            endpoints: [start_pos, end_pos],
                            tolerances: [start_tol, end_tol],
                            cache_fit_tolerance: curve
                                .as_ref()
                                .and_then(|carrier| curve_cache_tolerances.get(carrier).copied()),
                        });
                        nurbs_range_job = Some(job_idx);
                    }
                }
            }
        }
        prepared_edges.push(PreparedEdge {
            xmt: node.xmt(),
            id,
            curve,
            param_range,
            start,
            end,
            against_source,
            edge_tolerance,
            stated_tolerance: decoded_tolerance(fields.tolerance()),
            nurbs_range_job,
        });
    }
    let workers = topology_workers.max(1);
    let precomputed_ranges: Vec<Option<([f64; 2], bool)>> = if workers > 1 && range_jobs.len() >= 4
    {
        ctx.fork_prefix(workers, &range_jobs, |fork_ctx, job| {
            let Some(SolvedCurveGeometry::Nurbs(nurbs)) =
                ir.geometry.curves[job.curve_index].geometry.solved()
            else {
                return Some(None);
            };
            vertex_range_nurbs(
                fork_ctx,
                nurbs,
                job.endpoints,
                job.tolerances,
                job.cache_fit_tolerance,
            )
            .ok()
        })
    } else {
        Vec::new()
    };
    for PreparedEdge {
        xmt,
        id,
        curve,
        mut param_range,
        mut start,
        mut end,
        mut against_source,
        mut edge_tolerance,
        stated_tolerance,
        nurbs_range_job,
    } in prepared_edges
    {
        if param_range.is_none() {
            let derived = if let Some(job_idx) = nurbs_range_job {
                if let Some(&cached) = precomputed_ranges.get(job_idx) {
                    cached
                } else {
                    let job = &range_jobs[job_idx];
                    match ir.geometry.curves[job.curve_index].geometry.solved() {
                        Some(SolvedCurveGeometry::Nurbs(nurbs)) => vertex_range_nurbs(
                            ctx,
                            nurbs,
                            job.endpoints,
                            job.tolerances,
                            job.cache_fit_tolerance,
                        )?,
                        _ => None,
                    }
                }
            } else {
                vertex_range(
                    ctx,
                    ir,
                    &curve_indices,
                    curve.as_ref(),
                    [
                        vertex_positions.get(&start).copied(),
                        vertex_positions.get(&end).copied(),
                    ],
                    curve
                        .as_ref()
                        .and_then(|carrier| curve_cache_tolerances.get(carrier).copied()),
                )?
            };
            if let Some((range, reverse_edge)) = derived {
                param_range = Some(range);
                annotations.derived(&id, "carrier.param_range")?;
                if reverse_edge {
                    std::mem::swap(&mut start, &mut end);
                    against_source = !against_source;
                }
            }
        }
        // The stored senses order an edge without a range only relative to its curve record, so
        // its vertices can still sit on an open spline in the reverse order.
        if param_range.is_none() && start != end {
            let runs_against_curve = curve
                .as_ref()
                .and_then(|carrier| curve_indices.get(carrier).copied())
                .zip(vertex_positions.get(&start).copied())
                .zip(vertex_positions.get(&end).copied())
                .is_some_and(|((curve_index, (start_position, _)), (end_position, _))| {
                    open_spline_runs_from_end_to_start(
                        &ir.geometry.curves[curve_index].geometry,
                        start_position,
                        end_position,
                    )
                });
            if runs_against_curve {
                std::mem::swap(&mut start, &mut end);
                against_source = !against_source;
            }
        }
        if let Some(fit_tolerance) = curve
            .as_ref()
            .filter(|_| host.chart_edge_tolerance)
            .and_then(|carrier| chart_fit_tolerances.get(carrier).copied())
        {
            let mut chart_tolerance = fit_tolerance;
            if let (Some(carrier), Some(range)) = (&curve, param_range) {
                if let Some(curve_index) = curve_indices.get(carrier).copied() {
                    let geometry = &ir.geometry.curves[curve_index].geometry;
                    for (parameter, vertex) in range.into_iter().zip([&start, &end]) {
                        let Some(&(position, _)) = vertex_positions.get(vertex) else {
                            continue;
                        };
                        if let Some(point) = curve_point_cache.point_with_budget(
                            carrier,
                            geometry,
                            parameter,
                            adaptive_geometry_budget,
                        )? {
                            chart_tolerance = chart_tolerance.max(point.get().distance(position));
                        }
                    }
                }
            }
            if edge_tolerance.is_none_or(|stated| stated.get() < chart_tolerance) {
                edge_tolerance = cadmpeg_ir::scalar::PositiveLength::new(chart_tolerance);
                annotations.derived(&id, "tolerance")?;
                chart_edges.insert(id.clone(), stated_tolerance);
            }
        }
        ir.geometry.edges.push(Edge {
            id: id.clone(),
            carrier: cadmpeg_ir::topology::EdgeCarrier::new(curve, param_range)
                .map_err(CodecError::malformed)?,
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(start, end)),
            tolerance: edge_tolerance,
        });
        edges.insert(xmt, id);
        if against_source {
            edges_against_source.insert(xmt);
        }
    }
    let mut edge_curves_by_id: Lookup<EdgeId, CurveId> = Lookup::default();
    for edge in &ir.geometry.edges {
        if let Some(curve) = edge.curve() {
            edge_curves_by_id.insert(edge.id.clone(), curve.clone());
        }
    }
    let mut faces: BTreeMap<u32, FaceId> = BTreeMap::new();
    let mut face_surfaces_by_xmt: Lookup<u32, &SurfaceId> = Lookup::default();
    let mut pending_faces: Vec<PendingFace> = Vec::new();
    for node in graph
        .of_kind(NodeKind::Face)
        .filter(|node| valid_face_xmts.contains(&node.xmt()))
    {
        let Some(fields) = node.face_fields() else {
            left_out.give_up(
                NodeKind::Face,
                node,
                unresolved(format!("FACE {} has fields that do not decode", node.xmt())),
            )?;
            continue;
        };
        let Some(shell_ref) = fields
            .shell
            .and_then(|target| shells.get(&u32::from(target)))
        else {
            left_out.drop_with_or_give_up(
                (NodeKind::Face, node),
                left_out_id(XtIdentityKind::Face, node.xmt())?,
                fields
                    .shell
                    .map(|target| (NodeKind::Shell, u32::from(target))),
                || unresolved(format!("FACE {} names no emitted SHELL", node.xmt())),
            )?;
            continue;
        };
        let Some(surface_ref) = fields
            .surface
            .and_then(|target| surfaces.get(&u32::from(target)))
        else {
            let needs = fields.surface.map(u32::from).and_then(|xmt| {
                left_out
                    .get_xmt(xmt)
                    .or_else(|| refused_carriers.get(&xmt))
                    .cloned()
            });
            if let Some(needs) = needs {
                left_out.drop_with(
                    (NodeKind::Face, node.xmt()),
                    left_out_id(XtIdentityKind::Face, node.xmt())?,
                    &needs,
                );
            } else {
                left_out.give_up(
                    NodeKind::Face,
                    node,
                    unresolved(format!("FACE {} names no decoded SURFACE", node.xmt())),
                )?;
            }
            continue;
        };
        let id: FaceId = scope.id_from_display_kind(
            host.profiles.identity.kind(XtIdentityKind::Face),
            node.xmt(),
        )?;
        annotate_node(
            annotations,
            &id,
            source_stream,
            node,
            label_for(host.projection, XtProjectionSite::Face, "FACE"),
        );
        if decoded_tolerance(fields.tolerance()).is_some() {
            write_fields(annotations, host.projection, XtProjectionSite::Face, &id)?;
        }

        if !fields.sense_stated {
            projection_issues.push(XtProjectIssue::FaceSenseUnstated {
                stream: stream_index,
                face_xmt: node.xmt(),
                face: id.clone(),
            });
        }
        let sense = face_sense(graph, &fields);
        if sense != fields.sense {
            annotations.derived(&id, "sense")?;
        }
        pending_faces.push(PendingFace {
            xmt: node.xmt(),
            id: id.clone(),
            shell: shell_ref.clone(),
            surface: surface_ref.clone(),
            sense,
            tolerance: decoded_tolerance(fields.tolerance()),
        });
        face_surfaces_by_xmt.insert(node.xmt(), surface_ref);
        faces.insert(node.xmt(), id);
    }
    leave_out_unresolved_boundaries(
        &mut left_out,
        (graph, &left_out_id),
        &face_loop_failures,
        (&valid_edge_xmts, &valid_vertex_xmts),
        &valid_loop_rings,
        &unresolved,
    )?;
    let mut loops: BTreeMap<u32, LoopId> = BTreeMap::new();
    let mut loop_surfaces: Lookup<u32, &SurfaceId> = Lookup::default();
    let mut loop_specs: BTreeMap<u32, (LoopId, FaceId)> = BTreeMap::new();
    let mut partial_faces: BTreeSet<FaceId> = BTreeSet::new();
    for &loop_xmt in valid_loop_rings.keys() {
        let Some(node) = graph.get(NodeKind::Loop, loop_xmt) else {
            continue;
        };
        let Some(fields) = node.loop_fields() else {
            continue;
        };
        let id: LoopId = scope.id_from_display_kind(
            host.profiles.identity.kind(XtIdentityKind::Loop),
            node.xmt(),
        )?;
        let Some(face_ref) = fields.face.and_then(|target| faces.get(&u32::from(target))) else {
            left_out.drop_with_or_give_up(
                (NodeKind::Loop, node),
                id,
                fields
                    .face
                    .map(|target| (NodeKind::Face, u32::from(target))),
                || unresolved(format!("LOOP {loop_xmt} names no emitted FACE")),
            )?;
            continue;
        };
        let ring = valid_loop_rings[&loop_xmt];
        // The first FIN of the ring that does not resolve, with the record it
        // names and projection left out.
        let unresolved_fin = if let [fin_xmt] = ring {
            graph.isolated_fin_vertex(*fin_xmt).map(|vertex| {
                (!vertices.contains_key(&vertex)).then_some(Some((NodeKind::Vertex, vertex)))
            })
        } else {
            None
        }
        .unwrap_or_else(|| {
            ring.iter().find_map(|fin_xmt| {
                let edge = if let Some(fields) = graph.fin_fields_of(*fin_xmt) {
                    fields.edge.map(u32::from)
                } else if graph.get(NodeKind::Fin, *fin_xmt).is_none() {
                    return Some(Some((NodeKind::Fin, *fin_xmt)));
                } else {
                    None
                };
                (!edge.is_some_and(|xmt| edges.contains_key(&xmt)))
                    .then(|| edge.map(|xmt| (NodeKind::Edge, xmt)))
            })
        });
        if let Some(needs) = unresolved_fin {
            projection_issues.push(XtProjectIssue::LoopRingUnresolved {
                stream: stream_index,
                loop_xmt,
                face: face_ref.clone(),
                loop_id: id.clone(),
            });
            partial_faces.insert(face_ref.clone());
            left_out.drop_with_or_give_up((NodeKind::Loop, node), id, needs, || {
                unresolved(format!(
                    "LOOP {loop_xmt} has a FIN that names no emitted EDGE"
                ))
            })?;
            left_out.mark((NodeKind::Loop, loop_xmt), face_ref.clone());
            continue;
        }
        annotate_node(
            annotations,
            &id,
            source_stream,
            node,
            label_for(host.projection, XtProjectionSite::Loop, "LOOP"),
        );
        if let Some(&surface_ref) = fields
            .face
            .and_then(|target| face_surfaces_by_xmt.get(&u32::from(target)))
        {
            loop_surfaces.insert(node.xmt(), surface_ref);
        }
        loop_specs.insert(node.xmt(), (id.clone(), face_ref.clone()));
        loops.insert(node.xmt(), id);
    }
    let mut fin_ids = BTreeMap::new();
    for xmt in &valid_fin_xmts {
        if graph.fin_fields_of(*xmt).is_some_and(|fields| {
            fields
                .loop_xmt
                .is_some_and(|target| loops.contains_key(&u32::from(target)))
        }) {
            fin_ids.insert(
                *xmt,
                scope.id_from_display_kind::<CoedgeId>(
                    host.profiles.identity.kind(XtIdentityKind::Coedge),
                    xmt,
                )?,
            );
        } else if graph.vertex_loop_fin_fields_of(*xmt).is_none() {
            if let Some(node) = graph.get(NodeKind::Fin, *xmt) {
                left_out.drop_with_or_give_up(
                    (NodeKind::Fin, node),
                    left_out_id(XtIdentityKind::Coedge, *xmt)?,
                    graph
                        .fin_fields_of(*xmt)
                        .and_then(|fields| fields.loop_xmt)
                        .map(|target| (NodeKind::Loop, u32::from(target))),
                    || unresolved(format!("FIN {xmt} names no emitted LOOP")),
                )?;
            }
        }
    }
    // Preserve the endpoint proof only when the admitted carrier is the exact
    // intersection candidate consumed by the later attachment pass. A valid
    // unrelated coedge pcurve must not become a general admission shortcut.
    let mut endpoint_witnesses = EndpointWitnesses::new();
    let mut intersection_pcurves = IntersectionPcurveIndex::new();
    let owners = ir.geometry.procedural_curve_owners();
    for procedural in &ir.geometry.procedural_curves {
        let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
        else {
            continue;
        };
        let Some(owner) = owners.get(procedural.id.as_str()) else {
            continue;
        };
        for side in context.sides() {
            let (Some(surface), Some(pcurve)) = (&side.surface, &side.pcurve) else {
                continue;
            };
            intersection_pcurves.insert(
                (owner.clone(), surface.clone()),
                (
                    pcurve.geometry.clone(),
                    context.parameter_range().endpoints(),
                    procedural.cache_fit_tolerance(),
                ),
            );
        }
    }
    let mut deferred_fins: BTreeMap<u32, DeferredFinCandidate> = BTreeMap::new();
    let (valid_pcurve_fins, fallback_pcurves) = {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let tasks: Vec<_> = fin_ids
            .keys()
            .filter_map(|fin_xmt| {
                let fields = graph.fin_fields_of(*fin_xmt)?;
                let edge = fields
                    .edge
                    .and_then(|target| edges.get(&u32::from(target)))?;
                let support = *fields
                    .loop_xmt
                    .and_then(|target| loop_surfaces.get(&u32::from(target)))?;
                let carrier_xmt = u32::from(fields.curve_xmt?);
                if pcurve_supports.get(&carrier_xmt) != Some(support) {
                    return None;
                }
                let carrier_id = pcurves.get(&carrier_xmt)?;
                let use_range = trim_ranges
                    .get(&carrier_xmt)
                    .copied()
                    .and_then(ordered_parameter_range);
                let carrier =
                    index.pcurves(carrier_id.as_str(), cadmpeg_ir::index::StandardIndex)?;
                let parameter_range = use_range
                    .or(carrier
                        .parameter_range()
                        .map(cadmpeg_ir::units::FiniteVector::get))
                    .or_else(|| pcurve_parameter_range(&carrier.geometry));
                Some((*fin_xmt, edge, support, carrier, parameter_range))
            })
            .collect();
        let checks = check_fin_endpoints_with_workers(
            &index,
            &tasks,
            fin_pcurve_check_budget,
            topology_workers,
        )?;
        let mut valid_pcurve_fins: Membership<u32> = Membership::default();
        for ((fin_xmt, edge, support, carrier, parameter_range), check) in
            tasks.into_iter().zip(checks)
        {
            let endpoints = match check {
                PcurveEndpointCheck::Matched(endpoints) => endpoints,
                check => {
                    let missed = check == PcurveEndpointCheck::Mismatched;
                    if !missed || blend_check_reads_incomplete_lane(&index, support) {
                        deferred_fins.insert(
                            fin_xmt,
                            (
                                edge.clone(),
                                support.clone(),
                                carrier.id.clone(),
                                parameter_range,
                                missed,
                            ),
                        );
                    }
                    continue;
                }
            };
            let Some(curve) = index
                .edges(edge.as_str(), cadmpeg_ir::index::StandardIndex)
                .and_then(|edge| edge.curve())
            else {
                continue;
            };
            let Some(parameter_range) = parameter_range else {
                continue;
            };
            valid_pcurve_fins.insert(fin_xmt);
            let key = (curve.clone(), support.clone());
            if intersection_pcurves
                .get(&key)
                .is_some_and(|(geometry, range, _)| {
                    *geometry == carrier.geometry && *range == parameter_range
                })
            {
                endpoint_witnesses.entry(key).or_default().push((
                    carrier.geometry.clone(),
                    parameter_range,
                    endpoints,
                ));
            }
        }
        let int_pcurve_keys: Membership<(&str, &str)> = intersection_pcurves
            .keys()
            .map(|(c, s)| (c.as_str(), s.as_str()))
            .collect();
        let fallback_pcurves = fin_ids
            .keys()
            .map(|fin_xmt| -> Result<Option<_>, CodecError> {
                if valid_pcurve_fins.contains(fin_xmt) {
                    return Ok(None);
                }
                let candidate = (|| -> Result<Option<_>, CodecError> {
                    let Some(fields) = graph.fin_fields_of(*fin_xmt) else {
                        return Ok(None);
                    };
                    let Some(edge) = fields.edge.and_then(|target| edges.get(&u32::from(target)))
                    else {
                        return Ok(None);
                    };
                    let Some(&support_ref) = fields
                        .loop_xmt
                        .and_then(|target| loop_surfaces.get(&u32::from(target)))
                    else {
                        return Ok(None);
                    };
                    let Some(carrier) = edge_curves_by_id.get(edge) else {
                        return Ok(None);
                    };
                    if !int_pcurve_keys.contains(&(carrier.as_str(), support_ref.as_str())) {
                        return Ok(None);
                    }
                    let support: SurfaceId = support_ref.clone();
                    let lookup = (carrier.clone(), support.clone());
                    let Some((geometry, parameter_range, fit_tolerance)) =
                        intersection_pcurves.get(&lookup)
                    else {
                        return Ok(None);
                    };
                    Ok(Some((
                        edge,
                        support,
                        geometry.clone(),
                        *parameter_range,
                        *fit_tolerance,
                    )))
                })()?;
                let Some((edge, support, geometry, parameter_range, fit_tolerance)) = candidate
                else {
                    return Ok(None);
                };
                Ok(pcurve_matches_edge_range_with_index_and_budget(
                    &index,
                    edge,
                    &support,
                    &geometry,
                    None,
                    fit_tolerance.map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
                    adaptive_geometry_budget,
                )?
                .then_some((
                    *fin_xmt,
                    (support, geometry, parameter_range, fit_tolerance),
                )))
            })
            .try_fold(BTreeMap::new(), |mut values, candidate| {
                if let Some((fin_xmt, pcurve)) = candidate? {
                    values.insert(fin_xmt, pcurve);
                }
                Ok::<_, CodecError>(values)
            })?;
        (valid_pcurve_fins, fallback_pcurves)
    };
    let mut serialized_branch_pcurves = BTreeSet::new();
    let mut deferred_fin_pcurves = Vec::new();
    let mut rejected_fin_pcurves = 0_usize;
    for &fin_xmt in fin_ids.keys() {
        let Some(fields) = graph.fin_fields_of(fin_xmt) else {
            continue;
        };
        let Some(loop_id_ref) = fields
            .loop_xmt
            .and_then(|target| loops.get(&u32::from(target)))
        else {
            continue;
        };
        let Some(edge_ref) = fields.edge.and_then(|target| edges.get(&u32::from(target))) else {
            continue;
        };
        let Some(id_ref) = fin_ids.get(&fin_xmt) else {
            continue;
        };
        let Some(node) = graph.get(NodeKind::Fin, fin_xmt) else {
            continue;
        };
        let loop_id: LoopId = loop_id_ref.clone();
        let edge: EdgeId = edge_ref.clone();
        let id: CoedgeId = id_ref.clone();
        annotate_node(
            annotations,
            &id,
            source_stream,
            node,
            label_for(host.projection, XtProjectionSite::Coedge, "FIN"),
        );
        let partner = fields
            .other
            .and_then(|target| fin_ids.get(&u32::from(target)))
            .cloned();
        let radial_next = partner.as_ref().unwrap_or(&id).clone();
        let support = fields
            .loop_xmt
            .and_then(|target| loop_surfaces.get(&u32::from(target)))
            .copied()
            .cloned();
        let pcurve_use_range = fields.curve_xmt.and_then(|target| {
            let range = *trim_ranges.get(&u32::from(target))?;
            if graph
                .get(NodeKind::TrimmedCurve, u32::from(target))
                .is_some()
            {
                fin_trim_use_range(range)
            } else {
                ordered_parameter_range(range)
            }
        });
        let mut pcurve = if valid_pcurve_fins.contains(&node.xmt()) {
            fields
                .curve_xmt
                .and_then(|target| pcurves.get(&u32::from(target)))
                .cloned()
        } else {
            None
        };
        let edge_curve = edge_curves_by_id.get(&edge);
        if let (Some(pcurve), Some(edge_curve), Some(support)) =
            (pcurve.as_ref(), edge_curve, support.as_ref())
        {
            if fields
                .curve_xmt
                .and_then(|target| curves.get(&u32::from(target)))
                == Some(edge_curve)
            {
                serialized_branch_pcurves.insert((
                    edge_curve.clone(),
                    support.clone(),
                    pcurve.clone(),
                ));
            }
        }
        let attached_pcurve_use_range = pcurve.as_ref().and_then(|pcurve_id| {
            let range = pcurve_use_range?;
            let geometry = pcurve_indices
                .get(pcurve_id)
                .and_then(|index| ir.geometry.pcurves.get(*index))
                .map(|pcurve| &pcurve.geometry);
            Some(match geometry {
                Some(geometry) => snap_pcurve_use_range(geometry, range)?,
                None => range,
            })
        });
        if pcurve.is_none() {
            if let Some((_support, geometry, parameter_range, fit_tolerance)) =
                fallback_pcurves.get(&fin_xmt)
            {
                let pcurve_id: PcurveId = scope.id_from_display_kind(
                    host.profiles
                        .identity
                        .kind(XtIdentityKind::IntersectionPcurve),
                    fin_xmt,
                )?;
                annotations.note(
                    &pcurve_id,
                    source_stream,
                    cadmpeg_core::decode::u64_from_index(node.pos()),
                    Some(
                        host.profiles
                            .annotation
                            .label(XtAnnotationSite::IntersectionPcurve),
                    ),
                );
                let stated_range = (pcurve_parameter_range(geometry) != Some(*parameter_range))
                    .then_some(*parameter_range);
                for (field, exactness) in host
                    .projection
                    .annotation_fields(XtProjectionSite::IntersectionPcurve)
                {
                    if stated_range.is_none() && *field == "metadata.form.parameter_range" {
                        continue;
                    }
                    annotations.field_exactness(&pcurve_id, *field, exactness.into_ir())?;
                }
                if fit_tolerance.is_some() {
                    annotations.derived(&pcurve_id, "metadata.form.fit_tolerance")?;
                }

                ir.geometry.pcurves.push(Pcurve {
                    id: pcurve_id.clone(),
                    geometry: geometry.clone(),
                    metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                        None,
                        stated_range
                            .map(|range| {
                                cadmpeg_ir::units::FiniteVector::new(range)
                                    .ok_or(PcurveMetadata::NON_FINITE_PARAMETER_RANGE)
                                    .map_err(cadmpeg_core::CodecError::malformed)
                            })
                            .transpose()?,
                        *fit_tolerance,
                    ),
                });
                pcurve = Some(pcurve_id);
            }
        }

        if pcurve.is_none() {
            if let Some((edge, support, carrier, witness_range, missed)) =
                deferred_fins.remove(&fin_xmt)
            {
                let use_range = pcurve_use_range.and_then(|range| {
                    pcurve_indices
                        .get(&carrier)
                        .and_then(|index| ir.geometry.pcurves.get(*index))
                        .map_or(Some(range), |pcurve| {
                            snap_pcurve_use_range(&pcurve.geometry, range)
                        })
                });
                deferred_fin_pcurves.push(DeferredFinPcurve {
                    coedge: id.clone(),
                    edge,
                    support,
                    pcurve: carrier,
                    witness_range,
                    use_range,
                    missed_before_completion: missed,
                });
            } else if edge_curve.is_some()
                && fields
                    .curve_xmt
                    .is_some_and(|target| pcurves.contains_key(&u32::from(target)))
            {
                rejected_fin_pcurves += 1;
            }
        }
        let mut pcurve_uses = Vec::new();
        if let Some(pcurve) = pcurve {
            pcurve_uses.push(cadmpeg_ir::topology::PcurveUse {
                pcurve,
                isoparametric: None,
                parameter_range: attached_pcurve_use_range
                    .map(cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new)
                    .transpose()
                    .map_err(CodecError::malformed)?,
            });
        }
        let sense = if fields
            .edge
            .is_some_and(|target| edges_against_source.contains(&u32::from(target)))
        {
            reversed(fields.sense)
        } else {
            fields.sense
        };
        ir.geometry.coedges.push(Coedge {
            id: id.clone(),
            owner_loop: loop_id.clone(),
            edge,
            radial_next,
            sense,
            pcurves: pcurve_uses,
            use_curve: None,
        });
    }
    let mut face_loops: BTreeMap<FaceId, Vec<LoopId>> = BTreeMap::new();
    for rings in face_loop_rings.values() {
        for (loop_xmt, fin_xmts) in rings {
            let Some((id, face)) = loop_specs.get(loop_xmt) else {
                continue;
            };
            let boundary = if let Some(vertex) = isolated_fin_vertex(graph, fin_xmts, &vertices) {
                cadmpeg_ir::topology::LoopBoundary::Vertex {
                    vertex,
                    pcurves: Vec::new(),
                }
            } else {
                let mut coedges = Vec::new();
                let mut all_resolved = true;
                for fin_xmt in fin_xmts {
                    let Some(fin_id) = fin_ids.get(fin_xmt) else {
                        all_resolved = false;
                        break;
                    };

                    coedges.push(fin_id.clone());
                }
                let ring = if all_resolved {
                    cadmpeg_ir::topology::LoopRing::new(coedges, Vec::new()).ok()
                } else {
                    None
                };
                let Some(ring) = ring else {
                    projection_issues.push(XtProjectIssue::LoopRingUnresolved {
                        stream: stream_index,
                        loop_xmt: *loop_xmt,
                        face: face.clone(),
                        loop_id: id.clone(),
                    });
                    partial_faces.insert(face.clone());
                    if let Some(node) = graph.get(NodeKind::Loop, *loop_xmt) {
                        let needs = fin_xmts
                            .iter()
                            .find(|fin_xmt| !fin_ids.contains_key(*fin_xmt))
                            .map(|fin_xmt| (NodeKind::Fin, *fin_xmt));
                        left_out.drop_with_or_give_up(
                            (NodeKind::Loop, node),
                            id.clone(),
                            needs,
                            || {
                                unresolved(format!(
                                    "LOOP {loop_xmt} states a FIN ring that forms no coedge ring"
                                ))
                            },
                        )?;
                        left_out.mark((NodeKind::Loop, *loop_xmt), face.clone());
                    }
                    continue;
                };
                cadmpeg_ir::topology::LoopBoundary::Ring(ring)
            };

            ir.geometry.loops.push(Loop {
                id: id.clone(),
                face: face.clone(),
                boundary,
            });
            let key: FaceId = face.clone();

            let loops = match face_loops.entry(key) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => entry.insert(Vec::new()),
            };

            loops.push(id.clone());
        }
    }
    let mut surface_indices: Lookup<&str, usize> = Lookup::with_capacity_and_hasher(
        ir.geometry.surfaces.len(),
        cadmpeg_ir::index::FastBuildHasher::default(),
    );
    for (index, surface) in ir.geometry.surfaces.iter().enumerate() {
        surface_indices.entry(surface.id.as_str()).or_insert(index);
    }
    let pending_surface_indices: Vec<Option<usize>> = pending_faces
        .iter()
        .map(|pending| surface_indices.get(pending.surface.as_str()).copied())
        .collect();
    drop(surface_indices);
    for (pending, surface_idx) in pending_faces.into_iter().zip(pending_surface_indices) {
        let boundary_failed = if let Some(failure) = face_loop_failures.remove(&pending.xmt) {
            projection_issues.push(XtProjectIssue::FaceLoopUnresolved {
                stream: stream_index,
                face_xmt: pending.xmt,
                face: pending.id.clone(),
                failure,
            });
            true
        } else {
            false
        };
        // A cut the chain of this FACE reaches stays reported beside the give-up
        // of the LOOP it stops at: the two issues name different records, and
        // the FACE loses the loops after the cut either way.
        if let Some(cut @ FaceLoopFailure::LoopChainCut { .. }) = later_cuts.remove(&pending.xmt) {
            projection_issues.push(XtProjectIssue::FaceLoopUnresolved {
                stream: stream_index,
                face_xmt: pending.xmt,
                face: pending.id.clone(),
                failure: cut,
            });
        }
        let mut loops = face_loops.remove(&pending.id).unwrap_or_default();
        let face_node = graph.get(NodeKind::Face, pending.xmt);
        let has_null_loop_ref = face_node
            .and_then(Node::face_fields)
            .is_some_and(|fields| fields.loop_xmt.is_none());
        if loops.is_empty() && !boundary_failed && has_null_loop_ref {
            if let Some(sphere) = surface_idx
                .and_then(|index| ir.geometry.surfaces[index].geometry.solved())
                .and_then(|solved| match solved {
                    SolvedSurfaceGeometry::Sphere(sphere) => Some(*sphere),
                    _ => None,
                })
            {
                loops = whole_sphere_pole_loops(
                    ir,
                    annotations,
                    (&scope, host),
                    face_node,
                    &pending.id,
                    &sphere,
                )?;
            }
        }
        let partial = boundary_failed || partial_faces.contains(&pending.id);
        let loops = if partial {
            cadmpeg_ir::topology::FaceLoops::PartialUnspecified { loops }
        } else {
            let surface = if loops.is_empty() {
                surface_idx.map(|index| &ir.geometry.surfaces[index].geometry)
            } else {
                None
            };
            let (loops, unbounded) =
                cadmpeg_ir::topology::FaceLoops::unspecified_on(loops, surface);
            if let Some(kind) = unbounded {
                projection_issues.push(XtProjectIssue::FaceBoundaryUnstated {
                    stream: stream_index,
                    face_xmt: pending.xmt,
                    face: pending.id.clone(),
                    surface: kind,
                });
            }
            loops
        };
        ir.geometry.faces.push(Face {
            id: pending.id,
            shell: pending.shell,
            surface: pending.surface,
            sense: pending.sense,
            loops,
            name: None,
            color: None,
            tolerance: pending.tolerance,
        });
    }
    attach_tolerant_edge_intersections_with_budget(
        ir,
        graph,
        &edges,
        (&scope, source_stream),
        annotations,
        adaptive_geometry_budget,
        host.profiles,
    )?;
    intersection_index.complete_from_stream(ir, intersection_starts);
    complete_tolerant_intersection_pcurves_from_serialized_branches_for_stream_with_budget(
        ctx,
        ir,
        &serialized_branch_pcurves,
        intersection_starts.coedges,
        intersection_starts.procedural_curves,
        annotations,
        completion_geometry_budget,
    )?;
    if host.derive_intersection_lanes {
        complete_exact_boundary_intersection_pcurves_with_budget_and_workers(
            ir,
            annotations,
            (procedural_start, completion_ledger),
            exact_transfer_budget,
            completion_geometry_budget,
            topology_workers,
        )?;
    }
    intersection_index.complete_new_pcurves_from_stream(ir, intersection_starts.pcurves);

    let owned_edges: Membership<&str> = ir
        .geometry
        .coedges
        .iter()
        .map(|coedge| coedge.edge.as_str())
        .collect();
    let mut fins_by_edge: Lookup<u32, u32> = Lookup::default();
    let mut fins_by_vertex: Lookup<u32, u32> = Lookup::default();
    for fin_xmt in &valid_fin_xmts {
        if left_out.get(NodeKind::Fin, *fin_xmt).is_none() {
            continue;
        }
        let fields = graph.fin_fields_of(*fin_xmt);
        if let Some(edge) = fields.and_then(|fields| fields.edge) {
            fins_by_edge.entry(u32::from(edge)).or_insert(*fin_xmt);
        }
        if let Some(vertex) = fields.and_then(|fields| fields.vertex) {
            fins_by_vertex.entry(u32::from(vertex)).or_insert(*fin_xmt);
        }
    }
    let unowned_edge_indices: Lookup<&str, usize> = ir
        .geometry
        .edges
        .iter()
        .enumerate()
        .filter(|(_, edge)| !owned_edges.contains(edge.id.as_str()))
        .map(|(index, edge)| (edge.id.as_str(), index))
        .collect();
    let mut candidate_edges = Membership::default();
    for (edge_xmt, edge) in edges {
        if !owned_edges.contains(edge.as_str()) {
            if let Some(&edge_idx) = unowned_edge_indices.get(edge.as_str()) {
                for vertex in ir.geometry.edges[edge_idx].vertices() {
                    vertex_needs
                        .entry(vertex.clone())
                        .or_insert((NodeKind::Edge, edge_xmt));
                }
            }
            if let Some(node) = graph.get(NodeKind::Edge, edge_xmt) {
                left_out.drop_with_or_give_up(
                    (NodeKind::Edge, node),
                    edge.clone(),
                    fins_by_edge
                        .get(&edge_xmt)
                        .map(|fin_xmt| (NodeKind::Fin, *fin_xmt)),
                    || unresolved(format!("EDGE {edge_xmt} has no emitted FIN")),
                )?;
            }
        }
        candidate_edges.insert(edge);
    }
    ir.geometry.edges.retain(|edge| {
        !candidate_edges.contains(&edge.id) || owned_edges.contains(edge.id.as_str())
    });
    let retained_vertices: Membership<&str> = ir
        .geometry
        .edges
        .iter()
        .flat_map(|edge| edge.vertices().map(VertexId::as_str))
        .chain(ir.geometry.loops.iter().filter_map(|loop_| {
            if let cadmpeg_ir::topology::LoopBoundary::Vertex { vertex, .. } = &loop_.boundary {
                Some(vertex.as_str())
            } else {
                None
            }
        }))
        .collect();
    let scope_prefix = scope.prefix();
    let vertex_xmts: Lookup<&VertexId, u32> = vertices.iter().map(|(xmt, id)| (id, *xmt)).collect();
    for vertex in &ir.geometry.vertices {
        if !vertex.id.as_str().starts_with(&scope_prefix)
            || retained_vertices.contains(vertex.id.as_str())
        {
            continue;
        }
        let xmt = vertex_xmts.get(&vertex.id).copied();
        let needs = vertex_needs.get(&vertex.id).copied().or_else(|| {
            xmt.and_then(|xmt| fins_by_vertex.get(&xmt))
                .map(|fin_xmt| (NodeKind::Fin, *fin_xmt))
        });
        match xmt.and_then(|xmt| graph.get(NodeKind::Vertex, xmt)) {
            Some(node) => left_out.drop_with_or_give_up(
                (NodeKind::Vertex, node),
                vertex.id.clone(),
                needs,
                || unresolved(format!("VERTEX {} is on no emitted EDGE", node.xmt())),
            )?,
            None => left_out.drop_built(vertex.id.clone(), needs),
        }
    }
    ir.geometry.vertices.retain(|vertex| {
        !vertex.id.as_str().starts_with(&scope_prefix)
            || retained_vertices.contains(vertex.id.as_str())
    });
    split_partial_hierarchy(ir, annotations, (&scope, host), &hierarchy_shells, derived)?;
    Ok(TopologyProjection {
        endpoint_witnesses,
        deferred_fin_pcurves,
        rejected_fin_pcurves,
        reanchored_edge_intervals,
        off_chart_edge_intervals,
        dropped_edge_intervals,
        derived_body,
        chart_edges,
    })
}

/// The LOOP a face's chain names that is missing, that names no FACE, or that
/// another FACE owns. The null reference and node `0` both name no FACE. A
/// pointer that names a record which is no FACE keeps the chain unresolved.
fn chain_cut(graph: &Graph, face_xmt: u32, failure: FaceLoopFailure) -> Option<u32> {
    let FaceLoopFailure::InvalidLoopChain { loop_xmt } = failure else {
        return None;
    };
    let Some(node) = graph.get(NodeKind::Loop, loop_xmt) else {
        return Some(loop_xmt);
    };
    let owner = node
        .loop_fields()?
        .face
        .filter(|owner| u32::from(*owner) > 1);
    let cuts = match owner {
        None => true,
        Some(owner) => graph
            .get(NodeKind::Face, u32::from(owner))
            .is_some_and(|face| face.xmt() != face_xmt),
    };
    cuts.then_some(loop_xmt)
}

/// Leaves out the boundary of each FACE whose loop chain does not resolve,
/// except the LOOPs in `stated_loops`, which projection states. Each other
/// LOOP that names such a FACE is given up, or is dropped with the FACE where projection left the FACE out. Each
/// FIN of that LOOP is dropped with it, and each EDGE and VERTEX that such a
/// FIN names, or an EDGE that names such a FIN, is dropped with the FIN when
/// projection has no candidate for it.
fn leave_out_unresolved_boundaries(
    left_out: &mut LeftOut<'_, '_>,
    (graph, id): (
        &Graph,
        &impl Fn(XtIdentityKind, u32) -> Result<Identity, CodecError>,
    ),
    failures: &BTreeMap<u32, FaceLoopFailure>,
    (edge_candidates, vertex_candidates): (&BTreeSet<u32>, &BTreeSet<u32>),
    stated_loops: &BTreeMap<u32, &[u32]>,
    unresolved: &impl Fn(String) -> XtLoss,
) -> Result<(), CodecError> {
    if failures.is_empty() {
        return Ok(());
    }
    let mut fins_by_loop: BTreeMap<u32, Vec<&Node>> = BTreeMap::new();
    for fin in graph.of_kind(NodeKind::Fin) {
        let loop_xmt = match graph.fin_fields_of(fin.xmt()) {
            Some(fields) => fields.loop_xmt,
            None => graph
                .vertex_loop_fin_fields_of(fin.xmt())
                .and_then(|fields| fields.loop_xmt),
        };
        if let Some(loop_xmt) = loop_xmt {
            fins_by_loop
                .entry(u32::from(loop_xmt))
                .or_default()
                .push(fin);
        }
    }
    let mut edges_by_fin: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for edge in graph.of_kind(NodeKind::Edge) {
        if let Some(fin) = edge.edge_fields().and_then(|fields| fields.fin) {
            edges_by_fin
                .entry(u32::from(fin))
                .or_default()
                .push(edge.xmt());
        }
    }
    for node in graph.of_kind(NodeKind::Loop) {
        let Some(face_xmt) = node
            .loop_fields()
            .and_then(|fields| fields.face.map(u32::from))
        else {
            continue;
        };
        let Some(failure) = failures.get(&face_xmt) else {
            continue;
        };
        if stated_loops.contains_key(&node.xmt()) {
            continue;
        }
        let needs = if left_out.get(NodeKind::Face, face_xmt).is_some() {
            Some((NodeKind::Face, face_xmt))
        } else {
            given_up_cause(graph, left_out, failure, node.xmt())
        };
        left_out.drop_with_or_give_up(
            (NodeKind::Loop, node),
            id(XtIdentityKind::Loop, node.xmt())?,
            needs,
            || {
                unresolved(format!(
                    "LOOP {} of FACE {face_xmt} is withheld: the face's loop chain does not \
                     resolve: {failure}",
                    node.xmt()
                ))
            },
        )?;
        left_out.mark(
            (NodeKind::Loop, node.xmt()),
            id(XtIdentityKind::Face, face_xmt)?,
        );
        let Some(loop_entry) = left_out.get(NodeKind::Loop, node.xmt()).cloned() else {
            continue;
        };
        for fin in fins_by_loop.get(&node.xmt()).into_iter().flatten() {
            let (needs, edges, vertex) = match graph.fin_fields_of(fin.xmt()) {
                Some(fields) => {
                    left_out.drop_with(
                        (NodeKind::Fin, fin.xmt()),
                        id(XtIdentityKind::Coedge, fin.xmt())?,
                        &loop_entry,
                    );
                    let Some(fin_entry) = left_out.get(NodeKind::Fin, fin.xmt()).cloned() else {
                        continue;
                    };
                    let edges = fields
                        .edge
                        .map(u32::from)
                        .into_iter()
                        .chain(edges_by_fin.get(&fin.xmt()).into_iter().flatten().copied())
                        .collect::<Vec<_>>();
                    (fin_entry, edges, fields.vertex)
                }
                None => (
                    loop_entry.clone(),
                    Vec::new(),
                    graph
                        .vertex_loop_fin_fields_of(fin.xmt())
                        .and_then(|fields| fields.vertex),
                ),
            };
            for edge in edges {
                if !edge_candidates.contains(&edge) && graph.get(NodeKind::Edge, edge).is_some() {
                    left_out.drop_with(
                        (NodeKind::Edge, edge),
                        id(XtIdentityKind::Edge, edge)?,
                        &needs,
                    );
                }
            }
            if let Some(vertex) = vertex.map(u32::from).filter(|vertex| {
                !vertex_candidates.contains(vertex)
                    && graph.get(NodeKind::Vertex, *vertex).is_some()
            }) {
                left_out.drop_with(
                    (NodeKind::Vertex, vertex),
                    id(XtIdentityKind::Vertex, vertex)?,
                    &needs,
                );
            }
        }
    }
    Ok(())
}

/// The POINT that the VERTEX `vertex` names, by kind and XMT index.
fn vertex_point_key(vertex: &Node) -> Option<(NodeKind, u32)> {
    vertex
        .vertex_fields()
        .and_then(|fields| fields.point)
        .map(|target| (NodeKind::Point, u32::from(target)))
}

/// The record whose give-up breaks the loop chain of a face at LOOP
/// `loop_xmt`, as `failure` states it: a FIN of the ring, a record that FIN
/// names, or the EDGE of a FIN, which the graph does not hold and another
/// site gave up.
fn given_up_cause(
    graph: &Graph,
    left_out: &LeftOut<'_, '_>,
    failure: &FaceLoopFailure,
    loop_xmt: u32,
) -> Option<(NodeKind, u32)> {
    let candidates = match *failure {
        FaceLoopFailure::InvalidFinRing {
            loop_xmt: failed,
            fin_xmt,
        } if failed == loop_xmt => {
            let fields = graph.fin_fields_of(fin_xmt);
            let mut candidates = vec![(NodeKind::Fin, fin_xmt)];
            if let Some(fields) = fields {
                candidates.extend(fields.vertex.map(|v| (NodeKind::Vertex, u32::from(v))));
                candidates.extend(
                    [fields.forward, fields.backward, fields.other]
                        .into_iter()
                        .flatten()
                        .map(|fin| (NodeKind::Fin, u32::from(fin))),
                );
            }
            candidates
        }
        FaceLoopFailure::UnresolvedLoopVertex {
            loop_xmt: failed,
            fin_xmt,
            vertex_xmt,
        } if failed == loop_xmt => std::iter::once((NodeKind::Fin, fin_xmt))
            .chain(vertex_xmt.map(|vertex| (NodeKind::Vertex, vertex)))
            .collect(),
        FaceLoopFailure::UnresolvedFinEdge {
            loop_xmt: failed,
            edge_xmt: Some(edge),
            ..
        } if failed == loop_xmt => vec![(NodeKind::Edge, edge)],
        _ => Vec::new(),
    };
    candidates
        .into_iter()
        .find(|&(kind, xmt)| graph.get(kind, xmt).is_none() && left_out.get(kind, xmt).is_some())
}

/// Bounds a face that covers a whole sphere by a vertex loop at each pole.
/// Parasolid stores such a face with no loop at all, but a neutral face
/// needs a boundary.
fn whole_sphere_pole_loops(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    (scope, host): (&XtIdScope, &XtProjectionHost<'_>),
    node: Option<&Node>,
    face: &FaceId,
    sphere: &cadmpeg_ir::geometry::analytic::SphereSurface,
) -> Result<Vec<LoopId>, CodecError> {
    let Some(node) = node else {
        return Ok(Vec::new());
    };
    let center = sphere.center().get();
    let axis = *sphere.frame().axis().as_raw();
    let radius = sphere.radius().get();
    let mut loops = Vec::new();
    for (name, signed) in [("south", -radius), ("north", radius)] {
        let Some(position) = FinitePoint3::new(Point3::new(
            center.x + signed * axis.x,
            center.y + signed * axis.y,
            center.z + signed * axis.z,
        )) else {
            return Ok(Vec::new());
        };
        let label = format!("sphere-pole-{}-{name}", node.xmt());
        let kind = |kind| host.profiles.identity.kind(kind);
        let point: PointId = scope.id_from_display_kind(kind(XtIdentityKind::Point), &label)?;
        let vertex: VertexId = scope.id_from_display_kind(kind(XtIdentityKind::Vertex), &label)?;
        let id: LoopId = scope.id_from_display_kind(kind(XtIdentityKind::Loop), &label)?;
        annotations.exactness(&point, cadmpeg_ir::Exactness::Inferred);
        annotations.exactness(&vertex, cadmpeg_ir::Exactness::Inferred);
        ir.geometry
            .points
            .push(Point::new(point.clone(), position, None));
        ir.geometry.vertices.push(Vertex {
            id: vertex.clone(),
            point,
            tolerance: None,
        });
        ir.geometry.loops.push(Loop {
            id: id.clone(),
            face: face.clone(),
            boundary: cadmpeg_ir::topology::LoopBoundary::Vertex {
                vertex,
                pcurves: Vec::new(),
            },
        });
        loops.push(id);
    }
    Ok(loops)
}

/// One Parasolid stream whose unresolved carrier references are retained.
pub(crate) struct UnresolvedTopologyStream<'inputs> {
    /// Ordinal of the stream in the caller's stream list.
    pub(crate) stream_index: usize,
    /// Node graph decoded from the stream.
    pub(crate) graph: &'inputs Graph,
    /// Emitted surface carriers by XMT identity, extended with the retained
    /// unresolved surfaces.
    pub(crate) surfaces: &'inputs mut BTreeMap<u32, SurfaceId>,
    /// Emitted curve carriers by XMT identity, extended with the retained
    /// unresolved curves.
    pub(crate) curves: &'inputs mut BTreeMap<u32, CurveId>,
    /// Emitted parameter-space curves by XMT identity.
    pub(crate) pcurves: &'inputs BTreeMap<u32, PcurveId>,
    /// Stream handle the emitted annotations name.
    pub(crate) source_stream: &'inputs cadmpeg_ir::annotations::StreamHandle,
    /// Host facts this projection reads.
    pub(crate) host: &'inputs XtProjectionHost<'inputs>,
}

/// Retain an unknown surface or curve carrier for every face and edge reference
/// that names no decoded carrier, so the emitted model keeps the reference.
///
/// # Errors
///
/// Returns [`CodecError`] when a minted identity leaves the identity grammar.
pub(crate) fn retain_unresolved_topology_carriers(
    ir: &mut CadIr,
    unresolved_topology_stream: UnresolvedTopologyStream<'_>,
    annotations: &mut AnnotationBuilder,
) -> Result<(), CodecError> {
    let UnresolvedTopologyStream {
        stream_index,
        graph,
        surfaces,
        curves,
        pcurves,
        source_stream,
        host,
    } = unresolved_topology_stream;

    let scope = host
        .profiles
        .identity
        .scope(XtScopeRole::Stream(stream_index))?;
    let unknown: UnknownId = host
        .profiles
        .identity
        .scope(XtScopeRole::Container)?
        .id_from_display_kind(
            host.profiles.identity.kind(XtIdentityKind::RetainedStream),
            stream_index,
        )?;
    for face in graph.of_kind(NodeKind::Face) {
        let Some(surface_xmt) = face
            .face_fields()
            .and_then(|fields| fields.surface.map(u32::from))
        else {
            continue;
        };
        if surface_xmt <= 1 || surfaces.contains_key(&surface_xmt) {
            continue;
        }
        let id: SurfaceId = scope.id_from_display_kind(
            host.profiles
                .identity
                .kind(XtIdentityKind::UnresolvedSurface),
            format_args!("unknown-{surface_xmt}"),
        )?;
        annotations.note(
            &id,
            source_stream,
            cadmpeg_core::decode::u64_from_index(face.pos()),
            Some(
                host.profiles
                    .annotation
                    .label(XtAnnotationSite::UnresolvedSurfaceReference),
            ),
        );
        write_exactness(
            annotations,
            host.projection,
            XtProjectionSite::UnresolvedSurface,
            &id,
        );

        ir.geometry.surfaces.push(Surface {
            id: id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                record: Some(unknown.clone()),
            }),
            source_object: None,
        });
        surfaces.insert(surface_xmt, id);
    }

    for edge in graph.of_kind(NodeKind::Edge) {
        let Some(curve_xmt) = edge
            .edge_fields()
            .and_then(|fields| fields.curve.map(u32::from))
        else {
            continue;
        };
        if curve_xmt <= 1 || curves.contains_key(&curve_xmt) || pcurves.contains_key(&curve_xmt) {
            continue;
        }
        let id: CurveId = scope.id_from_display_kind(
            host.profiles.identity.kind(XtIdentityKind::UnresolvedCurve),
            format_args!("unknown-{curve_xmt}"),
        )?;
        annotations.note(
            &id,
            source_stream,
            cadmpeg_core::decode::u64_from_index(edge.pos()),
            Some(
                host.profiles
                    .annotation
                    .label(XtAnnotationSite::UnresolvedCurveReference),
            ),
        );
        write_exactness(
            annotations,
            host.projection,
            XtProjectionSite::UnresolvedCurve,
            &id,
        );

        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: id.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                record: Some(unknown.clone()),
            }),
            source_object: None,
        });
        curves.insert(curve_xmt, id);
    }
    Ok(())
}

/// The first `FIN.curve` that resolves to a carrier, by `resolves`, among the
/// FINs of the edge whose `EDGE.fin` is `first_fin`, in radial order from
/// `EDGE.fin`.
fn edge_fin_curve_xmt(
    graph: &Graph,
    first_fin: u32,
    resolves: impl Fn(u32) -> bool,
) -> Option<u32> {
    let mut visited = BTreeSet::new();
    let mut current = first_fin;
    while visited.insert(current) {
        let fields = graph.fin_fields_of(current)?;
        if let Some(xmt) = fields
            .curve_xmt
            .map(u32::from)
            .filter(|xmt| *xmt > 1 && resolves(*xmt))
        {
            return Some(xmt);
        }
        current = u32::from(fields.other?);
    }
    None
}

/// Record one annotation linking an emitted identity to the source record.
pub(crate) fn annotate_node(
    annotations: &mut AnnotationBuilder,
    id: impl Into<cadmpeg_ir::annotations::AnnotationKey>,
    stream: &cadmpeg_ir::annotations::StreamHandle,
    node: &Node,
    tag: &str,
) {
    annotations.note(
        id,
        stream,
        cadmpeg_core::decode::u64_from_index(node.pos()),
        Some(tag),
    );
}

/// Source-record tag of one solved surface carrier.
pub(crate) fn surface_tag(
    annotation: &dyn super::identity::XtAnnotationProfile,
    geometry: &SolvedSurfaceGeometry,
) -> &'static str {
    match geometry {
        SolvedSurfaceGeometry::Plane(_) => annotation.label(XtAnnotationSite::Plane),
        SolvedSurfaceGeometry::Cylinder(_) => annotation.label(XtAnnotationSite::Cylinder),
        SolvedSurfaceGeometry::Cone(_) => annotation.label(XtAnnotationSite::Cone),
        SolvedSurfaceGeometry::Sphere(_) => annotation.label(XtAnnotationSite::Sphere),
        SolvedSurfaceGeometry::Torus(_) => annotation.label(XtAnnotationSite::Torus),
        SolvedSurfaceGeometry::Nurbs(_) => annotation.label(XtAnnotationSite::NurbsSurface),
        SolvedSurfaceGeometry::Polygonal(_) => annotation.label(XtAnnotationSite::PolygonalSurface),
        SolvedSurfaceGeometry::Transformed(placed) => surface_tag(annotation, placed.basis()),
        SolvedSurfaceGeometry::Unknown { .. } => annotation.label(XtAnnotationSite::UnknownSurface),
    }
}

/// Source-record tag of one solved curve carrier.
pub(crate) fn curve_tag(
    annotation: &dyn super::identity::XtAnnotationProfile,
    geometry: &SolvedCurveGeometry,
) -> &'static str {
    match geometry {
        SolvedCurveGeometry::Line(_) => annotation.label(XtAnnotationSite::Line),
        SolvedCurveGeometry::Circle(_) => annotation.label(XtAnnotationSite::Circle),
        SolvedCurveGeometry::Ellipse(_) => annotation.label(XtAnnotationSite::Ellipse),
        SolvedCurveGeometry::Parabola(_) => annotation.label(XtAnnotationSite::Parabola),
        SolvedCurveGeometry::Hyperbola(_) => annotation.label(XtAnnotationSite::Hyperbola),
        SolvedCurveGeometry::Degenerate(_) => annotation.label(XtAnnotationSite::DegenerateCurve),
        SolvedCurveGeometry::Nurbs(_) => annotation.label(XtAnnotationSite::NurbsCurve),
        SolvedCurveGeometry::Composite { .. } => annotation.label(XtAnnotationSite::CompositeCurve),
        SolvedCurveGeometry::Polyline(_) => annotation.label(XtAnnotationSite::Polyline),
        SolvedCurveGeometry::Transformed(placed) => curve_tag(annotation, placed.basis()),
        SolvedCurveGeometry::Unknown { .. } => annotation.label(XtAnnotationSite::UnknownCurve),
    }
}

/// Admit a metre tolerance in millimetres. The scaled value is finite and
/// positive exactly when the metre value is and scaling does not overflow,
/// and the negative missing-tolerance sentinel is refused by its sign.
pub(crate) fn decoded_tolerance(value: f64) -> Option<cadmpeg_ir::scalar::PositiveLength> {
    cadmpeg_ir::scalar::PositiveLength::new(value * 1000.0)
}

struct ClosedEdge<'inputs> {
    scope: &'inputs XtIdScope,
    profiles: XtProfiles<'inputs>,
    projection: &'inputs dyn EmittedProjectionHost,
    edge: &'inputs Node,
    position: FinitePoint3,
    source_stream: &'inputs cadmpeg_ir::annotations::StreamHandle,
    tolerance: Option<cadmpeg_ir::scalar::PositiveLength>,
}

/// Work cap of the evaluations that place one closed-edge vertex. The slice
/// is independent of the stream's adaptive geometry budget.
// resource-cap: MAX_CLOSED_EDGE_VERTEX_WORK = 4
const MAX_CLOSED_EDGE_VERTEX_WORK: usize = 1 << 24;

/// The end of the boundary-dummy FIN `fin_xmt`, whose vertex is null and
/// whose loop and FIN links are null, from the fin ring of the one VERTEX
/// that names it. The dummy runs its edge opposite to its partner FIN, so
/// its end is the partner's start, the vertex of the FIN before the partner
/// in its loop; another VERTEX, or no unique one, leaves the end unread.
fn dummy_fin_ring_end(
    graph: &crate::xt::topology::Graph,
    ring_vertices: &mut Option<BTreeMap<u32, Option<u32>>>,
    fin_xmt: u32,
    fin: &crate::xt::topology::FinFields,
) -> Option<u32> {
    let stated =
        |target: Option<crate::xmt::XmtTarget>| target.map(u32::from).filter(|&value| value > 1);
    if stated(fin.vertex).is_some()
        || stated(fin.loop_xmt).is_some()
        || stated(fin.forward).is_some()
        || stated(fin.backward).is_some()
    {
        return None;
    }
    let partner_xmt = stated(fin.other)?;
    let partner = graph.fin_fields_of(partner_xmt)?;
    if stated(partner.other) != Some(fin_xmt) || partner.edge != fin.edge {
        return None;
    }
    let before = graph.fin_fields_of(stated(partner.backward)?)?;
    let partner_start = stated(before.vertex)?;
    (ring_vertices
        .get_or_insert_with(|| graph.fin_ring_vertices())
        .get(&fin_xmt)
        == Some(&Some(partner_start)))
    .then_some(partner_start)
}

/// Whether a vertexless ring edge requires a partner FIN that names its FIN
/// back and has the opposite sense.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingPartners {
    /// The edge is withheld without such a partner.
    Required,
    /// The edge is admitted without such a partner.
    Optional,
}

/// Why a vertexless ring edge is refused (`parasolid.md` §5.3): a bounded
/// carrier must traverse the closed curve exactly once, and, where the host
/// requires `partners`, its FIN and the partner FIN must name each other and
/// the edge and the partner must have no vertex and the opposite sense.
fn ring_edge_refusal(
    graph: &crate::xt::topology::Graph,
    fin_xmt: u32,
    fin: &crate::xt::topology::FinFields,
    geometry: Option<&CurveGeometry>,
    range: Option<[f64; 2]>,
    partners: RingPartners,
) -> Option<&'static str> {
    if partners == RingPartners::Required {
        if let Some(refusal) = ring_partner_refusal(graph, fin_xmt, fin) {
            return Some(refusal);
        }
    }
    let (Some(range), Some(geometry)) = (range, geometry) else {
        return None;
    };
    let solved = match geometry {
        CurveGeometry::Solved(solved)
        | CurveGeometry::Procedural {
            cache: Some(solved),
            ..
        } => solved,
        CurveGeometry::Procedural { cache: None, .. } => return None,
    };
    let domain = solved.closed_traversal_range()?.endpoints();
    let [low, high] = [range[0].min(range[1]), range[0].max(range[1])];
    let once = match solved {
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => {
            high > low && high - low == domain[1] - domain[0]
        }
        _ => [low, high] == domain,
    };
    (!once).then_some("has a range that does not traverse its closed curve once")
}

/// The range over which a vertexless ring EDGE traverses its B-curve once,
/// from the first knot, where [`closed_edge_curve_point`] places its vertex.
/// A periodic B-curve traverses one period from there; another B-curve
/// traverses its knot domain when the domain starts at that knot. Circle and
/// ellipse rings take their phased full turn from
/// [`crate::xt::emitted::project::phase_full_turn_edge_ranges`].
fn ring_bcurve_domain(geometry: &CurveGeometry) -> Option<[f64; 2]> {
    let solved = geometry.solved()?;
    let SolvedCurveGeometry::Nurbs(nurbs) = solved else {
        return None;
    };
    let [low, high] = solved.closed_traversal_range()?.endpoints();
    let start = *nurbs.knots().first()?;
    if nurbs.periodic() {
        Some([start, start + (high - low)])
    } else {
        (start == low).then_some([low, high])
    }
}

/// Why the partner FIN of a ring edge's FIN does not close the ring.
fn ring_partner_refusal(
    graph: &crate::xt::topology::Graph,
    fin_xmt: u32,
    fin: &crate::xt::topology::FinFields,
) -> Option<&'static str> {
    let Some(partner_xmt) = fin
        .other
        .map(u32::from)
        .filter(|&xmt| xmt > 1 && xmt != fin_xmt)
    else {
        return Some("has no partner FIN");
    };
    let Some(partner) = graph.fin_fields_of(partner_xmt) else {
        return Some("names a partner FIN that does not decode");
    };
    if partner.other.map(u32::from) != Some(fin_xmt)
        || partner.edge != fin.edge
        || partner.vertex.is_some()
    {
        return Some("has a partner FIN that does not name it back");
    }
    (partner.sense == fin.sense).then_some("has two FINs of the same sense")
}

/// The point of a closed edge's curve `geometry` at the start of its range, or
/// at the first knot of a NURBS curve with no range.
fn closed_edge_curve_point(
    curve: &CurveId,
    geometry: &CurveGeometry,
    range: Option<[f64; 2]>,
    curve_point_cache: &mut CurvePointCache,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<FinitePoint3>, CodecError> {
    let parameter = range.map_or_else(
        // A procedural curve evaluates through its solved cache, in the
        // cache's parameter.
        || match geometry.solved() {
            Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
                nurbs.knots().first().copied().unwrap_or(0.0)
            }
            Some(SolvedCurveGeometry::Polyline(polyline)) => polyline
                .parameter_at(0)
                .map_or(0.0, cadmpeg_ir::scalar::FiniteReal::get),
            _ => 0.0,
        },
        |range| range[0],
    );
    let vertex_budget =
        GeometryWorkBudget::from_context(geometry_budget.ctx, MAX_CLOSED_EDGE_VERTEX_WORK);
    curve_point_cache.point_with_budget(curve, geometry, parameter, &vertex_budget)
}

/// The point of a surface-parameter curve: its pcurve at `parameter` mapped
/// through the support surface.
fn surface_curve_point(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    pcurve: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
    parameter: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<FinitePoint3>, CodecError> {
    let Some(surface) = index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    let admission = cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx);
    let Some(uv) = finite_or_refusal(admission.within_work_slice(geometry_budget, |admission| {
        cadmpeg_ir::eval::decode::pcurve_uv(admission, pcurve, parameter)
    }))?
    else {
        return Ok(None);
    };
    let uv = uv.get();
    if surface.geometry.procedural_construction().is_none() {
        return finite_or_refusal(admission.within_work_slice(geometry_budget, |admission| {
            cadmpeg_ir::eval::decode::surface_point(admission, &surface.geometry, uv.u, uv.v)
        }))
        .map_err(CodecError::from);
    }
    finite_or_refusal(admission.within_work_slice(geometry_budget, |admission| {
        cadmpeg_ir::eval::model_surface_point_by_id(admission, index, &surface.id, uv.u, uv.v)
    }))
    .map_err(CodecError::from)
}

fn synthesize_closed_edge_vertex(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    closed_edge: &ClosedEdge<'_>,
) -> Result<VertexId, CodecError> {
    let &ClosedEdge {
        scope,
        profiles,
        projection,
        edge,
        position,
        source_stream,
        tolerance,
    } = closed_edge;
    let point: PointId = scope.id_from_display_kind(
        profiles.identity.kind(XtIdentityKind::ClosedEdgePoint),
        format_args!("closed-edge-{}", edge.xmt()),
    )?;
    let vertex: VertexId = scope.id_from_display_kind(
        profiles.identity.kind(XtIdentityKind::ClosedEdgeVertex),
        format_args!("closed-edge-{}", edge.xmt()),
    )?;
    annotations.note(
        &point,
        source_stream,
        cadmpeg_core::decode::u64_from_index(edge.pos()),
        Some(profiles.annotation.label(XtAnnotationSite::ClosedEdgePoint)),
    );
    write_exactness(
        annotations,
        projection,
        XtProjectionSite::ClosedEdgePoint,
        &point,
    );
    annotations.note(
        &vertex,
        source_stream,
        cadmpeg_core::decode::u64_from_index(edge.pos()),
        Some(
            profiles
                .annotation
                .label(XtAnnotationSite::ClosedEdgeVertex),
        ),
    );
    write_exactness(
        annotations,
        projection,
        XtProjectionSite::ClosedEdgeVertex,
        &vertex,
    );

    ir.geometry
        .points
        .push(Point::new(point.clone(), position, None));

    ir.geometry.vertices.push(Vertex {
        id: vertex.clone(),
        point,
        tolerance,
    });
    Ok(vertex)
}

/// The interval of an edge with no stated range, from its vertices, and
/// whether the edge runs against its curve.
///
/// A circle or ellipse edge runs along the curve from `start` to `end`, the
/// full turn from the vertex when the edge is closed; each vertex lies within
/// its tolerance, or the linear resolution, of the carrier. A non-periodic
/// NURBS edge spans the unique curve parameters of its two vertices, else the
/// nearest parameters within the larger of the vertex
/// tolerances and the curve's cache fit tolerance.
///
/// # Errors
///
/// Returns [`CodecError`] when a bounded curve evaluation refuses to continue.
fn vertex_range_nurbs(
    ctx: &DecodeContext<'_>,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    [start, end]: [Point3; 2],
    [start_tolerance, end_tolerance]: [Option<f64>; 2],
    cache_fit_tolerance: Option<f64>,
) -> Result<Option<([f64; 2], bool)>, CodecError> {
    use super::emitted::carrier::LINEAR_RESOLUTION_MM;
    use super::emitted::project::{
        nurbs_parameter_at_point, nurbs_vertex_range_ref, InverseResolution,
    };
    if nurbs.periodic() {
        return Ok(None);
    }
    if let (InverseResolution::Unique(first), InverseResolution::Unique(last)) = (
        nurbs_parameter_at_point(ctx, nurbs, start)?,
        nurbs_parameter_at_point(ctx, nurbs, end)?,
    ) {
        return Ok(match first.partial_cmp(&last) {
            Some(std::cmp::Ordering::Less) => Some(([first, last], false)),
            Some(std::cmp::Ordering::Greater) => Some(([last, first], true)),
            _ => None,
        });
    }
    let allowance = [start_tolerance, end_tolerance, cache_fit_tolerance]
        .into_iter()
        .flatten()
        .fold(LINEAR_RESOLUTION_MM, f64::max);
    Ok(nurbs_vertex_range_ref(ctx, nurbs, [start, end], allowance)?
        .map(|(range, reversed, _)| (range, reversed)))
}

fn vertex_range(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    curve_indices: &Lookup<CurveId, usize>,
    curve: Option<&CurveId>,
    [start, end]: [Option<(Point3, Option<f64>)>; 2],
    cache_fit_tolerance: Option<f64>,
) -> Result<Option<([f64; 2], bool)>, CodecError> {
    use super::emitted::carrier::LINEAR_RESOLUTION_MM;
    use super::emitted::project::{conic_edge_range, looser_tolerance};
    let Some(geometry) = curve
        .and_then(|curve| curve_indices.get(curve))
        .and_then(|index| ir.geometry.curves.get(*index))
        .map(|curve| &curve.geometry)
    else {
        return Ok(None);
    };
    let (Some((start, start_tolerance)), Some((end, end_tolerance))) = (start, end) else {
        return Ok(None);
    };
    if let Some(SolvedCurveGeometry::Nurbs(nurbs)) = geometry.solved() {
        return vertex_range_nurbs(
            ctx,
            nurbs,
            [start, end],
            [start_tolerance, end_tolerance],
            cache_fit_tolerance,
        );
    }
    let allowance = |tolerance: Option<f64>| {
        tolerance.map_or(LINEAR_RESOLUTION_MM, |tolerance| {
            looser_tolerance(tolerance, LINEAR_RESOLUTION_MM)
        })
    };
    let closed = start.distance(end) <= LINEAR_RESOLUTION_MM;
    Ok(conic_edge_range(
        geometry,
        false,
        [start, end],
        [allowance(start_tolerance), allowance(end_tolerance)],
        closed,
    )
    .map(|(range, _)| (range, false)))
}

/// The point at the start of the cacheless surface curve `curve`: the
/// support surface at the start of the parameter-space curve that its
/// construction `construction` states. A support that the model evaluator
/// does not evaluate, such as a cacheless `BLEND_SURF`, evaluates through the
/// Parasolid carrier construction at the same support parameters.
fn surface_curve_start(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    curve: &CurveId,
    construction: &ProceduralCurveId,
    vertex_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<FinitePoint3>, CodecError> {
    let Some(ProceduralCurveDefinition::SurfaceCurve { family, .. }) = index
        .procedural_curves(construction.as_str(), cadmpeg_ir::index::StandardIndex)
        .map(ProceduralCurve::definition)
    else {
        return Ok(None);
    };
    let [start, _] = family.context().parameter_range().endpoints();
    let admission = cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(vertex_budget.ctx);
    match admission.within_work_slice(vertex_budget, |admission| {
        cadmpeg_ir::eval::model_curve_point_by_id(admission, index, curve, start)
    }) {
        Err(cadmpeg_ir::eval::EvaluationFailure::NoValue) => {}
        evaluated => return Ok(finite_or_refusal(evaluated)?),
    }
    let [Some((surface, pcurve)), None] = family
        .context()
        .sides()
        .each_ref()
        .map(|side| side.surface.as_ref().zip(side.pcurve.as_ref()))
    else {
        return Ok(None);
    };
    if pcurve.parameter_range.is_some() {
        return Ok(None);
    }
    lifted_curve_start(index, surface, &pcurve.geometry, start, vertex_budget)
}

/// The point of `surface` at the parameters that `pcurve` has at `start`,
/// through the Parasolid carrier construction for a support that the model
/// evaluator does not evaluate.
fn lifted_curve_start(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    pcurve: &PcurveGeometry,
    start: f64,
    vertex_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<FinitePoint3>, CodecError> {
    let admission = cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(vertex_budget.ctx);
    let Some(uv) = finite_or_refusal(admission.within_work_slice(vertex_budget, |admission| {
        cadmpeg_ir::eval::decode::pcurve_uv(admission, pcurve, start)
    }))?
    else {
        return Ok(None);
    };
    let uv = uv.get();
    Ok(
        super::carrier::blend::decoded_surface_point_inner_with_budget(
            index,
            surface,
            uv.u,
            uv.v,
            0,
            vertex_budget,
        )
        .map_err(CodecError::from)?
        .and_then(FinitePoint3::new),
    )
}

/// Clamp a raw trim range to the curve's parameter domain, in millimetres for
/// a line and in the stored parameterization otherwise.
///
/// Returns `None` when the range leaves the domain by more than modeler
/// floating-point noise.
pub(crate) fn canonical_trim_range(geometry: &CurveGeometry, raw: [f64; 2]) -> Option<[f64; 2]> {
    match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_)) => {
            let range = [raw[0] * 1000.0, raw[1] * 1000.0];
            range.into_iter().all(f64::is_finite).then_some(range)
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
            clamped_to_domain([*nurbs.knots().first()?, *nurbs.knots().last()?], raw)
        }
        _ => Some(raw),
    }
}

/// The trim range that an EDGE binding reads from a raw `TRIMMED_CURVE` range:
/// [`canonical_trim_range`], with a non-periodic B-spline range clamped to
/// its active knot domain. The binding checks the clamped ends against the edge
/// vertices.
///
/// Returns `None` when [`canonical_trim_range`] refuses a range on another
/// curve, when a bound is not finite, or when the clamp collapses a nonempty
/// range to one parameter.
pub(crate) fn bound_trim_range(geometry: &CurveGeometry, raw: [f64; 2]) -> Option<[f64; 2]> {
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = geometry else {
        return canonical_trim_range(geometry, raw);
    };
    if nurbs.periodic() {
        return canonical_trim_range(geometry, raw);
    }
    let domain = cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs)?.endpoints();
    let range = raw.map(|value| value.clamp(domain[0], domain[1]));
    (raw.into_iter().all(f64::is_finite) && (range[0] != range[1] || raw[0] == raw[1]))
        .then_some(range)
}

/// Clamp a raw trim range over a parameter-space B-spline to its knot domain
/// when it leaves that domain by no more than modeler floating-point noise.
///
/// Every other range is returned unchanged.
pub(crate) fn canonical_pcurve_trim_range(geometry: &PcurveGeometry, raw: [f64; 2]) -> [f64; 2] {
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return raw;
    };
    nurbs
        .knots()
        .first()
        .zip(nurbs.knots().last())
        .and_then(|(first, last)| clamped_to_domain([*first, *last], raw))
        .unwrap_or(raw)
}

/// `raw` clamped to `domain`, or `None` when it leaves the domain by more than
/// modeler floating-point noise.
fn clamped_to_domain(domain: [f64; 2], raw: [f64; 2]) -> Option<[f64; 2]> {
    let epsilon = EPS_EMIT_CANONICAL_TRIM_RANGE_E6 * (1.0 + domain[0].abs().max(domain[1].abs()));
    if raw
        .iter()
        .any(|value| *value < domain[0] - epsilon || *value > domain[1] + epsilon)
    {
        None
    } else {
        Some([
            raw[0].clamp(domain[0], domain[1]),
            raw[1].clamp(domain[0], domain[1]),
        ])
    }
}
// resource-cap: MAX_CURVE_POINT_CACHE_ENTRIES = N
const MAX_CURVE_POINT_CACHE_ENTRIES: usize = 131_072;

/// Curve-point evaluations of one stream, keyed by curve identity and parameter
/// bits.
///
/// The cache capacity is bounded; an evaluation that fills it still returns its
/// point.
#[derive(Default)]
struct CurvePointCache {
    entries: BTreeMap<CurveId, BTreeMap<u64, Option<FinitePoint3>>>,
    len: usize,
}

impl CurvePointCache {
    /// Evaluate one curve point, reusing a cached result for the same curve and
    /// parameter bits.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError`] when a bounded curve evaluation refuses to
    /// continue.
    fn point_with_budget(
        &mut self,
        curve: &CurveId,
        geometry: &CurveGeometry,
        parameter: f64,
        geometry_budget: &GeometryWorkBudget<'_>,
    ) -> Result<Option<FinitePoint3>, CodecError> {
        let bits = parameter.to_bits();
        if let Some(point) = self.entries.get(curve).and_then(|values| values.get(&bits)) {
            return Ok(*point);
        }
        let point = finite_or_refusal(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                .within_work_slice(geometry_budget, |admission| {
                    cadmpeg_ir::eval::decode::curve_point(admission, geometry, parameter)
                }),
        )?;
        // A point that an exhausted budget did not reach stays uncached, so a
        // later evaluation in a slice of its own can reach it.
        if self.len < MAX_CURVE_POINT_CACHE_ENTRIES
            && (point.is_some() || !geometry_budget.exhausted())
        {
            if !self.entries.contains_key(curve) {
                self.entries.insert(curve.clone(), BTreeMap::new());
            }
            if let Some(values) = self.entries.get_mut(curve) {
                values.insert(bits, point);
                self.len += 1;
            }
        }
        Ok(point)
    }
}

/// Sense of a curve carrier relative to its parameterization.
///
/// A `TRIMMED_CURVE` applies its sense after that of its basis curve, so each
/// `-` in the chain of basis curves reverses the direction once
/// (`parasolid.md` §6.4).
fn curve_sense(
    graph: &Graph,
    reversed_curves: &BTreeSet<u32>,
    mut xmt: u32,
) -> Option<cadmpeg_ir::topology::Sense> {
    let mut reverse = false;
    let mut seen = BTreeSet::new();
    let mut saw_any = false;
    while seen.insert(xmt) {
        let node = [
            NodeKind::Line,
            NodeKind::Circle,
            NodeKind::Ellipse,
            NodeKind::Intersection,
            NodeKind::BCurve,
            NodeKind::TrimmedCurve,
            NodeKind::SpCurve,
        ]
        .into_iter()
        .find_map(|kind| graph.get(kind, xmt));
        let Some(node) = node else {
            if reversed_curves.contains(&xmt) {
                saw_any = true;
                reverse = !reverse;
            }
            break;
        };
        let Some((sense, _)) = node.common_header() else {
            break;
        };
        saw_any = true;
        if sense == cadmpeg_ir::topology::Sense::Reversed {
            reverse = !reverse;
        }
        if node.kind() != NodeKind::TrimmedCurve {
            break;
        }
        let Some([basis]) = node.compact_tail_references::<1>() else {
            break;
        };
        if basis <= 1 {
            break;
        }
        xmt = basis;
    }
    saw_any.then_some(if reverse {
        cadmpeg_ir::topology::Sense::Reversed
    } else {
        cadmpeg_ir::topology::Sense::Forward
    })
}

/// Distance in millimetres within which a vertex lies at a sphere pole: the
/// modeller linear resolution, `1e-8` m.
const POLE_VERTEX_RESOLUTION_MM: f64 = 1.0e-5;

/// The pole of a sphere at which `pcurve` lies, when the support is a sphere
/// and the pcurve holds the latitude at `±π/2`: the edge it bounds is a point.
fn sphere_pole_of_pcurve(surface: &SurfaceGeometry, pcurve: &PcurveGeometry) -> Option<Point3> {
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere)) = surface else {
        return None;
    };
    let latitudes = match pcurve {
        PcurveGeometry::Line(line) => {
            (line.direction().as_raw().v == 0.0).then(|| vec![line.origin().get().v])?
        }
        PcurveGeometry::Nurbs { nurbs } => nurbs
            .pole_rows()
            .raw_points()
            .into_iter()
            .map(|pole| pole.v)
            .collect(),
        _ => return None,
    };
    let latitude = *latitudes.first()?;
    if latitude.abs() != std::f64::consts::FRAC_PI_2
        || latitudes
            .iter()
            .any(|value| value.to_bits() != latitude.to_bits())
    {
        return None;
    }
    let center = sphere.center().get();
    let axis = sphere.frame().axis().as_raw();
    let height = sphere.radius().get() * latitude.signum();
    Some(Point3::new(
        center.x + height * axis.x,
        center.y + height * axis.y,
        center.z + height * axis.z,
    ))
}

/// Orientation of a face relative to the model normal `∂u × ∂v` of its
/// emitted surface.
///
/// A NURBS carrier records its sense as `normal_reversed`, which the face
/// measurement applies itself.
pub(crate) fn face_sense(graph: &Graph, fields: &FaceFields) -> cadmpeg_ir::topology::Sense {
    let reverse = fields
        .surface
        .is_some_and(|target| model_normal_reversed(graph, u32::from(target)));
    if reverse {
        reversed(fields.sense)
    } else {
        fields.sense
    }
}

/// Whether the model normal `∂u × ∂v` of the carrier `xmt` is opposite the
/// sense-oriented normal of its record.
///
/// An analytic, swept, spun, or offset carrier states its sense only in the
/// record header. A spun carrier's model parameters transpose its serialized
/// parameters, and an offset carrier inherits the parameters of its
/// recursive support, so both reverse once more over a `SPUN_SURF`.
fn model_normal_reversed(graph: &Graph, xmt: u32) -> bool {
    let header_reversed = |node: &Node| {
        node.common_header()
            .is_some_and(|(sense, _)| sense == cadmpeg_ir::topology::Sense::Reversed)
    };
    if let Some(node) = [
        NodeKind::Plane,
        NodeKind::Cylinder,
        NodeKind::Cone,
        NodeKind::Sphere,
        NodeKind::Torus,
        NodeKind::SweptSurface,
    ]
    .into_iter()
    .find_map(|kind| graph.get(kind, xmt))
    {
        return header_reversed(node);
    }
    if let Some(node) = graph.get(NodeKind::SpunSurface, xmt) {
        return !header_reversed(node);
    }
    graph.get(NodeKind::OffsetSurface, xmt).is_some_and(|node| {
        header_reversed(node) != crate::xt::carrier::offset::spun_offset_lineage(graph, node)
    })
}

fn reversed(sense: cadmpeg_ir::topology::Sense) -> cadmpeg_ir::topology::Sense {
    match sense {
        cadmpeg_ir::topology::Sense::Forward => cadmpeg_ir::topology::Sense::Reversed,
        cadmpeg_ir::topology::Sense::Reversed => cadmpeg_ir::topology::Sense::Forward,
    }
}

/// A pcurve trim range can exceed the pcurve's knot domain by modeler
/// floating-point noise. Snap an endpoint within this relative distance of
/// the domain onto it; an endpoint farther outside drops the range.
const PCURVE_DOMAIN_SNAP_RELATIVE: f64 = 1.0e-6;

/// Extend each non-periodic, non-rational degree-1 pcurve whose trim ranges
/// leave its knot domain by more than the snap distance, so that the domain
/// covers every trim range. A degree-1 span continues as its line: a new end
/// knot pair and a pole on that line extend the first or last span, and the
/// serialized knots and poles keep their values. Returns the number of
/// extended pcurves.
///
/// # Errors
///
/// Returns [`CodecError`] when an extended pcurve leaves the shared NURBS
/// contract.
pub(crate) fn extend_linear_pcurve_domains(
    ir: &mut CadIr,
    pcurves: &BTreeMap<u32, PcurveId>,
    trim_ranges: &BTreeMap<u32, [f64; 2]>,
) -> Result<usize, CodecError> {
    let mut positions: Option<HashMap<&str, usize>> = None;
    let mut hulls: BTreeMap<&PcurveId, (usize, [f64; 2])> = BTreeMap::new();
    for (xmt, range) in trim_ranges {
        let Some(pcurve_id) = pcurves.get(xmt) else {
            continue;
        };
        let positions = positions.get_or_insert_with(|| {
            let mut positions = HashMap::new();
            for (position, pcurve) in ir.geometry.pcurves.iter().enumerate() {
                positions.entry(pcurve.id.as_str()).or_insert(position);
            }
            positions
        });
        let Some(&position) = positions.get(pcurve_id.as_str()) else {
            continue;
        };
        let pcurve = &ir.geometry.pcurves[position];
        if linear_pcurve_points(&pcurve.geometry).is_none()
            || snap_pcurve_use_range(&pcurve.geometry, *range).is_some()
        {
            continue;
        }
        let Some([lower, upper]) = ordered_parameter_range(*range) else {
            continue;
        };
        let (_, hull) = hulls.entry(pcurve_id).or_insert((position, [lower, upper]));
        hull[0] = hull[0].min(lower);
        hull[1] = hull[1].max(upper);
    }
    let hulls: Vec<(usize, [f64; 2])> = hulls.into_values().collect();
    let mut extended = 0;
    for (position, [lower, upper]) in hulls {
        let Some(pcurve) = ir.geometry.pcurves.get_mut(position) else {
            continue;
        };
        let Some((mut knots, mut points)) = linear_pcurve_points(&pcurve.geometry) else {
            continue;
        };
        let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
            continue;
        };
        if lower < first {
            let point = linear_pcurve_point(&knots[1..3], &points[0..2], lower);
            knots.insert(0, lower);
            knots[1] = lower;
            points.insert(0, point);
        }
        if upper > last {
            let count = points.len();
            let at = knots.len() - 3;
            let point = linear_pcurve_point(&knots[at..at + 2], &points[count - 2..count], upper);
            knots.pop();
            knots.push(upper);
            knots.push(upper);
            points.push(point);
        }
        let nurbs =
            cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(1, knots, points, None, false)
                .map_err(|error| CodecError::malformed(error.to_string()))?;
        pcurve.geometry = PcurveGeometry::Nurbs { nurbs };
        extended += 1;
    }
    Ok(extended)
}

/// The knots and poles of a clamped, non-periodic, non-rational degree-1
/// NURBS pcurve whose end spans have positive length.
fn linear_pcurve_points(geometry: &PcurveGeometry) -> Option<(Vec<f64>, Vec<Point2>)> {
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return None;
    };
    if nurbs.degree() != 1 || nurbs.periodic() || nurbs.weights().is_some() {
        return None;
    }
    let knots = nurbs.knots().as_slice().to_vec();
    let points: Vec<Point2> = nurbs
        .control_points()
        .into_iter()
        .map(cadmpeg_ir::units::FinitePoint2::get)
        .collect();
    let count = points.len();
    let clamped = count >= 2
        && knots.len() == count + 2
        && knots[0] == knots[1]
        && knots[count] == knots[count + 1]
        && knots[1] < knots[2]
        && knots[count - 1] < knots[count];
    clamped.then_some((knots, points))
}

/// The point at `parameter` on the line through the two poles of one
/// degree-1 span, whose knots are `span`.
fn linear_pcurve_point(span: &[f64], poles: &[Point2], parameter: f64) -> Point2 {
    let ratio = (parameter - span[0]) / (span[1] - span[0]);
    Point2 {
        u: poles[0].u + ratio * (poles[1].u - poles[0].u),
        v: poles[0].v + ratio * (poles[1].v - poles[0].v),
    }
}

/// Snap a pcurve trim range onto the pcurve's knot domain, admitting modeler
/// floating-point noise as a relative distance of the domain width.
///
/// A periodic pcurve keeps a range no wider than one period, which may cross
/// the seam. Returns `None` when an endpoint leaves the domain by more than
/// the snap distance.
/// The coedge use interval of a FIN whose curve is a `TRIMMED_CURVE`: the FIN
/// runs from `parm_1` to `parm_2` (`parasolid.md` §6.4).
fn fin_trim_use_range(range: [f64; 2]) -> Option<[f64; 2]> {
    (range.iter().all(|value| value.is_finite()) && range[0] != range[1]).then_some(range)
}

fn snap_pcurve_use_range(geometry: &PcurveGeometry, range: [f64; 2]) -> Option<[f64; 2]> {
    if let PcurveGeometry::Nurbs { nurbs } = geometry {
        if nurbs.periodic() {
            let [lower, upper] = cadmpeg_ir::eval::nurbs_pcurve_parameter_domain(
                nurbs.degree(),
                nurbs.knots().as_slice(),
                nurbs.pole_rows().count(),
            )?
            .endpoints();
            let period = upper - lower;
            let tolerance = PCURVE_DOMAIN_SNAP_RELATIVE * period.abs().max(1.0);
            return ((range[1] - range[0]).abs() <= period + tolerance).then_some(range);
        }
    }
    let Some([lower, upper]) = pcurve_parameter_range(geometry) else {
        return Some(range);
    };
    let tolerance = PCURVE_DOMAIN_SNAP_RELATIVE * (upper - lower).abs().max(1.0);
    let mut snapped = range;
    for value in &mut snapped {
        if *value < lower {
            if *value >= lower - tolerance {
                *value = lower;
            } else {
                return None;
            }
        } else if *value > upper {
            if *value <= upper + tolerance {
                *value = upper;
            } else {
                return None;
            }
        }
    }
    Some(snapped)
}

/// Inputs to orienting an edge's curve range against its endpoint vertices.
struct EdgeGeometryRange<'inputs> {
    /// Curve geometry the range parameterizes.
    geometry: &'inputs CurveGeometry,
    /// Identity of the curve carrier.
    curve: &'inputs CurveId,
    /// Raw range to orient.
    range: [f64; 2],
    /// Position of the edge start vertex.
    start_position: Point3,
    /// Tolerance of the edge start vertex, in millimetres.
    start_tolerance: Option<f64>,
    /// Position of the edge end vertex.
    end_position: Point3,
    /// Tolerance of the edge end vertex, in millimetres.
    end_tolerance: Option<f64>,
    /// Tolerance of the edge record, in millimetres.
    edge_tolerance: Option<f64>,
    /// Fit tolerance of the procedural curve cache, in millimetres.
    cache_fit_tolerance: Option<f64>,
    /// Linear tolerance of the document, in millimetres.
    document_tolerance: f64,
    /// Whether the curve carries a procedural construction.
    procedural_curve: bool,
}

/// The angle in radians by which a stated circle or ellipse sweep can exceed
/// a full turn through the rounding of its ends.
const EPS_CONIC_FULL_TURN_SWEEP: f64 = 1.0e-9;

/// Orient an edge's curve range so its evaluated endpoints match the edge
/// vertices, and report whether the edge runs against the curve direction.
///
/// A procedural curve that does not evaluate within the work budget keeps
/// the direction of the stated range: a decreasing range runs against the
/// curve. Returns `None` when the evaluated endpoints match neither vertex
/// order within tolerance.
///
/// # Errors
///
/// Returns [`CodecError`] when a bounded curve evaluation refuses to continue.
fn orient_edge_range_for_geometry_with_budget(
    edge_geometry_range: &EdgeGeometryRange<'_>,
    curve_point_cache: &mut CurvePointCache,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<([f64; 2], bool)>, CodecError> {
    let &EdgeGeometryRange {
        geometry,
        curve,
        range,
        start_position,
        start_tolerance,
        end_position,
        end_tolerance,
        edge_tolerance,
        cache_fit_tolerance,
        document_tolerance,
        procedural_curve,
    } = edge_geometry_range;

    let stated_against_curve = range[0] > range[1];
    let range = if stated_against_curve {
        [range[1], range[0]]
    } else {
        range
    };
    let range = match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)) => {
            let sweep = range[1] - range[0];
            if !(0.0..=std::f64::consts::TAU + EPS_CONIC_FULL_TURN_SWEEP).contains(&sweep) {
                return Ok(None);
            }
            let start = range[0].rem_euclid(std::f64::consts::TAU);
            [start, start + sweep]
        }
        _ => range,
    };
    let at = match (
        curve_point_cache.point_with_budget(curve, geometry, range[0], geometry_budget)?,
        curve_point_cache.point_with_budget(curve, geometry, range[1], geometry_budget)?,
    ) {
        (Some(start), Some(end)) => [start.get(), end.get()],
        _ if procedural_curve => {
            return Ok(Some((range, stated_against_curve)));
        }
        _ => return Ok(None),
    };
    let allowance = edge_range_allowance(
        [
            edge_tolerance,
            start_tolerance,
            end_tolerance,
            cache_fit_tolerance,
        ],
        document_tolerance,
    );
    Ok(orient_range_by_ends(
        range,
        at,
        [start_position, end_position],
        allowance,
    ))
}

/// The reading that gives an edge its curve range.
#[derive(Debug, Clone, Copy, PartialEq)]
enum EdgeRangeReading {
    /// The trim limits of the edge.
    Stated,
    /// The parameter domain of the curve.
    Domain,
    /// The closest points of a degree-1 B-curve to the edge vertices.
    Vertices,
    /// The trim limits of the edge, at the points of an intersection chart
    /// closest to vertices that lie on both supports off the chart, with the
    /// largest vertex distance in millimetres.
    OffChart(f64),
}

/// An oriented edge range, whether the edge runs against it, and the reading
/// that gives it.
type ReadEdgeRange = (([f64; 2], bool), EdgeRangeReading);

/// Orient an edge's range against its vertices, and name the reading that
/// gives the range.
///
/// `edge_geometry_range.range` holds the trim limits, or the curve domain
/// when `range_from_domain`. When the trim limits miss the vertices, the
/// range derives as for an edge without trim limits: from `domain_range`,
/// then from the closest points of a degree-1 B-curve to the vertices.
///
/// # Errors
///
/// Returns [`CodecError`] when a bounded curve evaluation refuses to continue.
fn orient_edge_range_with_budget(
    edge_geometry_range: &EdgeGeometryRange<'_>,
    domain_range: Option<[f64; 2]>,
    range_from_domain: bool,
    curve_point_cache: &mut CurvePointCache,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<ReadEdgeRange>, CodecError> {
    let reading = if range_from_domain {
        EdgeRangeReading::Domain
    } else {
        EdgeRangeReading::Stated
    };
    if let Some(oriented) = orient_edge_range_for_geometry_with_budget(
        edge_geometry_range,
        curve_point_cache,
        geometry_budget,
    )? {
        return Ok(Some((oriented, reading)));
    }
    if let Some(range) = domain_range.filter(|_| !range_from_domain) {
        let over_domain = EdgeGeometryRange {
            range,
            ..*edge_geometry_range
        };
        if let Some(oriented) = orient_edge_range_for_geometry_with_budget(
            &over_domain,
            curve_point_cache,
            geometry_budget,
        )? {
            return Ok(Some((oriented, EdgeRangeReading::Domain)));
        }
    }
    Ok(polyline_vertex_range(
        edge_geometry_range.geometry,
        [
            edge_geometry_range.start_position,
            edge_geometry_range.end_position,
        ],
        edge_range_allowance(
            [
                edge_geometry_range.edge_tolerance,
                edge_geometry_range.start_tolerance,
                edge_geometry_range.end_tolerance,
                edge_geometry_range.cache_fit_tolerance,
            ],
            edge_geometry_range.document_tolerance,
        ),
    )
    .map(|oriented| (oriented, EdgeRangeReading::Vertices)))
}

/// The largest of the stated edge, vertex, and cache-fit tolerances, at least
/// the document's linear tolerance.
pub(crate) fn edge_range_allowance(tolerances: [Option<f64>; 4], document_tolerance: f64) -> f64 {
    tolerances.into_iter().flatten().fold(
        cadmpeg_ir::units::COINCIDENCE_TOLERANCE.max(document_tolerance),
        f64::max,
    )
}

/// Orient `range`, whose ends evaluate to `at`, against the edge vertex
/// positions: whether the edge runs against the range, or `None` when neither
/// vertex order matches within `allowance`.
pub(crate) fn orient_range_by_ends(
    range: [f64; 2],
    at: [Point3; 2],
    [start_position, end_position]: [Point3; 2],
    allowance: f64,
) -> Option<([f64; 2], bool)> {
    if Point3::distance(at[0], start_position) <= allowance
        && Point3::distance(at[1], end_position) <= allowance
    {
        Some((range, false))
    } else if Point3::distance(at[1], start_position) <= allowance
        && Point3::distance(at[0], end_position) <= allowance
    {
        Some((range, true))
    } else {
        None
    }
}

/// The sub-range of a degree-1 polynomial B-curve between the edge vertex
/// positions, and whether the edge runs against it.
///
/// Each vertex maps to its closest point on the control polyline. The spans
/// within `allowance` of a vertex form one consecutive run, so the vertex has
/// one parameter. A closed polyline and coincident vertex parameters give
/// `None`.
pub(crate) fn polyline_vertex_range(
    geometry: &CurveGeometry,
    positions: [Point3; 2],
    allowance: f64,
) -> Option<([f64; 2], bool)> {
    let polyline = DegreeOnePolyline::of(geometry)?;
    let parameter = |target: Point3| {
        polyline
            .closest_within(target, |_| allowance)
            .map(|foot| foot.parameter)
    };
    let (start, end) = (parameter(positions[0])?, parameter(positions[1])?);
    match start.partial_cmp(&end)? {
        std::cmp::Ordering::Less => Some(([start, end], false)),
        std::cmp::Ordering::Greater => Some(([end, start], true)),
        std::cmp::Ordering::Equal => None,
    }
}

/// The control polyline of an open, non-periodic, degree-1 polynomial B-curve.
struct DegreeOnePolyline<'curve> {
    /// Control points.
    poles: Vec<Point3>,
    /// Knot vector, with one knot more at each end than the control points.
    knots: &'curve [f64],
}

/// The closest point of a control polyline to a target.
#[derive(Debug, Clone, Copy)]
struct PolylineFoot {
    /// The closest point.
    point: Point3,
    /// Its B-curve parameter.
    parameter: f64,
    /// Its distance from the target, in millimetres.
    distance: f64,
    /// The midpoint of the span that holds it.
    span_midpoint: Point3,
}

impl<'curve> DegreeOnePolyline<'curve> {
    /// The control polyline of `geometry`, or `None` for another curve or a
    /// closed polyline.
    fn of(geometry: &'curve CurveGeometry) -> Option<Self> {
        let SolvedCurveGeometry::Nurbs(nurbs) = geometry.solved()? else {
            return None;
        };
        if nurbs.degree() != 1 || nurbs.periodic() {
            return None;
        }
        let cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } = nurbs.pole_rows()
        else {
            return None;
        };
        let knots = nurbs.knots().as_slice();
        let poles = points.iter().map(|point| point.get()).collect::<Vec<_>>();
        if poles.len() < 2 || knots.len() != poles.len() + 2 || poles.first() == poles.last() {
            return None;
        }
        Some(Self { poles, knots })
    }

    /// The closest point of the polyline to `target`. The spans within
    /// `allowance(closest distance)` of `target` form one consecutive run;
    /// otherwise `None`.
    fn closest_within(
        &self,
        target: Point3,
        allowance: impl Fn(f64) -> f64,
    ) -> Option<PolylineFoot> {
        let feet = self
            .poles
            .windows(2)
            .enumerate()
            .filter_map(|(index, pair)| {
                let (start, end) = (self.knots[index + 1], self.knots[index + 2]);
                if end <= start {
                    return None;
                }
                let chord = pair[1].vector_from(pair[0]);
                let length_squared = chord.dot(chord);
                let fraction = if length_squared > 0.0 {
                    (target.vector_from(pair[0]).dot(chord) / length_squared).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let point = pair[0].translated(chord, fraction);
                Some(PolylineFoot {
                    point,
                    parameter: start + (end - start) * fraction,
                    distance: point.distance(target),
                    span_midpoint: pair[0].translated(chord, 0.5),
                })
            })
            .collect::<Vec<_>>();
        let nearest = feet
            .iter()
            .copied()
            .min_by(|left, right| left.distance.total_cmp(&right.distance))?;
        let bound = allowance(nearest.distance);
        let mut runs = 0_usize;
        let mut previous_within = false;
        for foot in &feet {
            let within = foot.distance <= bound;
            if within && !previous_within {
                runs += 1;
            }
            previous_within = within;
        }
        (runs == 1).then_some(nearest)
    }
}

/// The analytic support surfaces of an intersection curve carrier.
fn intersection_supports<'ir>(
    ir: &'ir CadIr,
    geometry: &CurveGeometry,
) -> Option<[&'ir SurfaceGeometry; 2]> {
    let construction = geometry.procedural_construction()?;
    let procedural = ir
        .geometry
        .procedural_curves
        .iter()
        .find(|procedural| &procedural.id == construction)?;
    let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition() else {
        return None;
    };
    let [first, second] = context.sides().each_ref().map(|side| {
        let support = side.surface.as_ref()?;
        ir.geometry
            .surfaces
            .iter()
            .find(|surface| &surface.id == support)
            .map(|surface| &surface.geometry)
    });
    Some([first?, second?])
}

/// Bind the trim limits of an edge on a degree-1 intersection chart whose
/// vertices lie off the chart.
///
/// Each trim limit evaluates within the allowance of the chart point closest
/// to its vertex. Each vertex lies within the allowance of both analytic
/// support surfaces. The vertex distance from the chart is at most the
/// allowance more than the largest distance from a support of that chart
/// point or of the midpoint of its chart span.
///
/// # Errors
///
/// Returns [`CodecError`] when a bounded curve evaluation refuses to continue.
fn off_chart_edge_range_with_budget(
    ir: &CadIr,
    edge_geometry_range: &EdgeGeometryRange<'_>,
    curve_point_cache: &mut CurvePointCache,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<ReadEdgeRange>, CodecError> {
    let &EdgeGeometryRange {
        geometry,
        curve,
        range,
        start_position,
        start_tolerance,
        end_position,
        end_tolerance,
        edge_tolerance,
        cache_fit_tolerance,
        document_tolerance,
        procedural_curve: _,
    } = edge_geometry_range;
    let (Some(polyline), Some(supports)) = (
        DegreeOnePolyline::of(geometry),
        intersection_supports(ir, geometry),
    ) else {
        return Ok(None);
    };
    let range = if range[0] > range[1] {
        [range[1], range[0]]
    } else {
        range
    };
    let (Some(first), Some(second)) = (
        curve_point_cache.point_with_budget(curve, geometry, range[0], geometry_budget)?,
        curve_point_cache.point_with_budget(curve, geometry, range[1], geometry_budget)?,
    ) else {
        return Ok(None);
    };
    let allowance = edge_range_allowance(
        [
            edge_tolerance,
            start_tolerance,
            end_tolerance,
            cache_fit_tolerance,
        ],
        document_tolerance,
    );
    let positions = [start_position, end_position];
    let [Some(start_foot), Some(end_foot)] = positions
        .map(|position| polyline.closest_within(position, |distance| distance + allowance))
    else {
        return Ok(None);
    };
    let Some((range, reverse_edge)) = orient_range_by_ends(
        range,
        [first.get(), second.get()],
        [start_foot.point, end_foot.point],
        allowance,
    ) else {
        return Ok(None);
    };
    let ends = if reverse_edge {
        [end_position, start_position]
    } else {
        positions
    };
    for (position, foot) in positions.into_iter().zip([start_foot, end_foot]) {
        let mut chart_departure = 0.0_f64;
        for support in supports {
            let Some((on_vertex, _)) = analytic_surface_foot(support, position) else {
                return Ok(None);
            };
            if on_vertex.distance(position) > allowance {
                return Ok(None);
            }
            for chart_point in [foot.point, foot.span_midpoint] {
                let Some((on_support, _)) = analytic_surface_foot(support, chart_point) else {
                    return Ok(None);
                };
                chart_departure = chart_departure.max(on_support.distance(chart_point));
            }
        }
        if foot.distance > chart_departure + allowance {
            return Ok(None);
        }
    }
    Ok(Some((
        (range, reverse_edge),
        EdgeRangeReading::OffChart(
            first
                .get()
                .distance(ends[0])
                .max(second.get().distance(ends[1])),
        ),
    )))
}

/// Build the unknown record that preserves one whole XT stream.
///
/// `kind` is the host identity kind text of a retained stream. `data` retains the stream bytes when the caller holds budget for them. With
/// `None` the record states the stream byte length and SHA-256 digest only.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] when the minted identity leaves the
/// identity grammar.
pub fn unknown_stream_record(
    scope: &XtIdScope,
    kind: &str,
    si: usize,
    offset: usize,
    bytes: &[u8],
    data: Option<Vec<u8>>,
) -> Result<UnknownRecord, CodecError> {
    let id: UnknownId = scope.id_from_display_kind(kind, si)?;
    let byte_offset = cadmpeg_core::decode::u64_from_index(offset);
    match data {
        Some(data) => Ok(UnknownRecord::retained(id, byte_offset, data, Vec::new())),
        None => {
            let digest = format!("{}", LowerHex(&sha256(bytes)));
            Ok(UnknownRecord::unavailable(
                id,
                byte_offset,
                cadmpeg_core::decode::u64_from_index(bytes.len()),
                digest,
                Vec::new(),
            ))
        }
    }
}

/// Ordered POINT carriers of one stream graph.
#[must_use]
pub fn ordered_point_candidates(graph: &Graph) -> Vec<(FinitePoint3, &Node)> {
    ordered_fixed_candidates(graph, [NodeKind::Point], Node::point_position)
}

/// Ordered analytic surface carriers of one stream graph.
#[must_use]
pub fn ordered_surface_candidates(graph: &Graph) -> Vec<(SurfaceGeometry, &Node)> {
    ordered_fixed_candidates(
        graph,
        [
            NodeKind::Plane,
            NodeKind::Cylinder,
            NodeKind::Cone,
            NodeKind::Sphere,
            NodeKind::Torus,
        ],
        Node::surface_geometry,
    )
}

/// Ordered analytic curve carriers of one stream graph.
#[must_use]
pub fn ordered_curve_candidates(graph: &Graph) -> Vec<(CurveGeometry, &Node)> {
    ordered_fixed_candidates(
        graph,
        [NodeKind::Line, NodeKind::Circle, NodeKind::Ellipse],
        Node::curve_geometry,
    )
}

/// Each graph-owned CONE record whose otherwise valid fields state a form
/// that has no surface, with the cause and text of its give-up. A half-angle
/// pair off the unit identity breaks the record's rules; a negative
/// half-angle field states a form that the decoder has no surface for.
#[must_use]
pub(crate) fn surface_refusals(si: usize, graph: &Graph) -> Vec<(&Node, Cause, String)> {
    graph
        .of_kind(NodeKind::Cone)
        .filter_map(|node| {
            let (cause, why) = match node.surface_refusal()? {
                SurfaceRefusal::Analytic(Refusal::ConeHalfAngleSign) => (
                    Cause::Undecoded,
                    "stores a negative half-angle sine or cosine",
                ),
                SurfaceRefusal::Analytic(Refusal::ConeHalfAngleIdentity) => (
                    Cause::Unreadable,
                    "stores a half-angle sine and cosine whose squared sum differs from one \
                     by more than 1e-9",
                ),
                SurfaceRefusal::Analytic(Refusal::Fields) => return None,
            };
            Some((
                node,
                cause,
                format!(
                    "parasolid#{si} CONE at byte {} {why}; the surface is not emitted.",
                    node.pos()
                ),
            ))
        })
        .collect()
}

/// Emits one offset surface when its support is already emitted.
pub(crate) struct OffsetEmitter<'a> {
    /// Model the surface is appended to.
    pub(crate) ir: &'a mut CadIr,
    /// Annotations the emitted carriers name.
    pub(crate) annotations: &'a mut AnnotationBuilder,
    /// Emitted surface carriers by XMT identity.
    pub(crate) surfaces_by_xmt: &'a mut BTreeMap<u32, SurfaceId>,
    /// Append-only procedural admission of the model.
    pub(crate) procedural_admission: &'a mut cadmpeg_ir::document::procedural::ProceduralAdmission,
    /// Saved offset carriers with their fit tolerances.
    pub(crate) saved: &'a BTreeMap<u32, (SurfaceId, f64)>,
    /// Carrier census the emitted offset surfaces count into.
    pub(crate) counts: &'a mut XtCarrierCensus,
    /// Identity scope of the stream.
    pub(crate) scope: &'a XtIdScope,
    /// Stream handle the emitted annotations name.
    pub(crate) source_stream: &'a StreamHandle,
    /// Source format of the emitted source objects.
    pub(crate) codec_format: cadmpeg_ir::design::names::CodecId,
    /// Identity and annotation profiles the emitted records read.
    pub(crate) profiles: XtProfiles<'a>,
    /// Projection policy the emitted records read.
    pub(crate) projection: &'a dyn EmittedProjectionHost,
}

impl OffsetEmitter<'_> {
    /// Emit the offset surface at `oi` when its support surface is emitted.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError`] when an identity, payload, or cache tolerance does
    /// not admit.
    pub(crate) fn try_emit(
        &mut self,
        oi: usize,
        offset: &OffsetSurface,
    ) -> Result<bool, CodecError> {
        let profiles = self.profiles;
        let Some(support_ref) = self.surfaces_by_xmt.get(&offset.state.support()) else {
            return Ok(false);
        };
        let support = support_ref.clone();
        let procedural_id: ProceduralSurfaceId = self.scope.id_from_display_kind(
            profiles.identity.kind(XtIdentityKind::OffsetConstruction),
            profiles.identity.carrier_key(oi, Some(offset.xmt)),
        )?;
        let (surface_id, cache_fit_tolerance) = if let Some((surface, fit_tolerance)) =
            self.saved.get(&offset.xmt)
        {
            (surface.clone(), Some(*fit_tolerance))
        } else {
            let surface_id: SurfaceId = self.scope.id_from_display_kind(
                profiles.identity.kind(XtIdentityKind::OffsetSurface),
                profiles.identity.carrier_key(oi, Some(offset.xmt)),
            )?;
            self.annotations.note(
                &surface_id,
                self.source_stream,
                cadmpeg_core::decode::u64_from_index(offset.pos),
                Some(profiles.annotation.label(XtAnnotationSite::OffsetSurface)),
            );
            write_fields(
                self.annotations,
                self.projection,
                XtProjectionSite::OffsetSurface,
                &surface_id,
            )?;

            self.ir.geometry.surfaces.push(Surface {
                id: surface_id.clone(),
                geometry: SurfaceGeometry::Procedural {
                    construction: procedural_id.clone(),
                    cache: None,
                },
                source_object: Some(SourceObjectAssociation {
                    geometry_role: None,
                    format: self.codec_format.clone(),
                    object_id: cadmpeg_core::text::NonBlankString::new(format!(
                        "{}:offset-surface-record#{}",
                        self.scope.prefix(),
                        offset.xmt
                    ))
                    .ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("source object_id must not be empty")
                    })?,
                    instance_path: Vec::new(),
                }),
            });
            (surface_id, None)
        };
        self.annotations.note(
            &procedural_id,
            self.source_stream,
            cadmpeg_core::decode::u64_from_index(offset.pos),
            Some(profiles.annotation.label(XtAnnotationSite::OffsetSurface)),
        );
        write_fields(
            self.annotations,
            self.projection,
            XtProjectionSite::OffsetConstruction,
            &procedural_id,
        )?;
        let distance = cadmpeg_ir::scalar::FiniteReal::new(
            offset.state.distance().get()
                * crate::xt::carrier::offset::offset_distance_factor(
                    self.ir,
                    &support,
                    offset.sense == cadmpeg_ir::topology::Sense::Reversed,
                ),
        )
        .ok_or_else(|| cadmpeg_core::CodecError::malformed("XT offset distance is not finite"))?;
        let admitted_payload =
            cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                support, distance,
            )
            .with_linear_support_extension(true);
        let mut definition = ProceduralSurfaceDefinition::Offset(admitted_payload);
        if let Some(tolerance) = cache_fit_tolerance {
            let cache = cadmpeg_ir::geometry::legacy_cache::LegacyCache::try_new(tolerance)
                .map_err(cadmpeg_core::CodecError::malformed)?;
            definition
                .set_legacy_cache(Some(cache))
                .map_err(cadmpeg_core::CodecError::malformed)?;
        }
        let procedural = ProceduralSurface::new(procedural_id, definition, None);
        let _attached = self.procedural_admission.add_surface(
            &mut self.ir.geometry,
            &surface_id.clone(),
            procedural,
        )?;
        self.surfaces_by_xmt.insert(offset.xmt, surface_id);
        self.counts.offset_surfaces += 1;
        Ok(true)
    }
}

/// Resolve every pending offset surface whose support chain is now emitted.
///
/// # Errors
///
/// Returns [`CodecError`] when an offset surface does not admit.
pub(crate) fn resolve_offsets(
    emitter: &mut OffsetEmitter<'_>,
    pending: &mut Vec<(usize, OffsetSurface)>,
) -> Result<(), CodecError> {
    loop {
        let remaining = pending.len();
        let mut next = Vec::new();
        for (oi, offset) in std::mem::take(pending) {
            if !emitter.try_emit(oi, &offset)? {
                next.push((oi, offset));
            }
        }
        let progress = next.len() < remaining;
        *pending = next;
        if !progress {
            break;
        }
    }
    Ok(())
}

fn ordered_fixed_candidates<T>(
    graph: &Graph,
    kinds: impl IntoIterator<Item = NodeKind>,
    graph_value: impl Fn(&Node) -> Option<T>,
) -> Vec<(T, &Node)> {
    let mut candidates = BTreeMap::new();
    for node in kinds.into_iter().flat_map(|kind| graph.of_kind(kind)) {
        if let Some(value) = graph_value(node) {
            candidates.insert(node.pos(), (value, node));
        }
    }
    candidates.into_values().collect()
}

/// Merge every endpoint witness of `source` into `target`.
pub(crate) fn extend_endpoint_witnesses(target: &mut EndpointWitnesses, source: EndpointWitnesses) {
    for (key, witnesses) in source {
        target.entry(key).or_default().extend(witnesses);
    }
}

/// Copy every endpoint witness of `source` into `target`.
pub(crate) fn copy_endpoint_witnesses(target: &mut EndpointWitnesses, source: &EndpointWitnesses) {
    for ((curve, surface), witnesses) in source {
        let key = (curve.clone(), surface.clone());

        let target_witnesses = match target.entry(key) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => entry.insert(Vec::new()),
        };

        for (geometry, range, endpoints) in witnesses {
            target_witnesses.push((geometry.clone(), *range, *endpoints));
        }
    }
}

/// The surfaces and curves that a face, an edge, or a construction of a used
/// carrier references.
fn used_carriers(ir: &CadIr) -> (Membership<SurfaceId>, Membership<CurveId>) {
    let surface_owners = ir.geometry.procedural_surface_owners();
    let mut surface_constructions: Lookup<&SurfaceId, Vec<&ProceduralSurfaceDefinition>> =
        Lookup::default();
    for procedural in &ir.geometry.procedural_surfaces {
        if let Some(owner) = surface_owners.get(procedural.id.as_str()) {
            surface_constructions
                .entry(owner)
                .or_default()
                .push(procedural.definition());
        }
    }
    let curve_owners = ir.geometry.procedural_curve_owners();
    let mut curve_constructions: Lookup<&CurveId, Vec<&ProceduralCurveDefinition>> =
        Lookup::default();
    for procedural in &ir.geometry.procedural_curves {
        if let Some(owner) = curve_owners.get(procedural.id.as_str()) {
            curve_constructions
                .entry(owner)
                .or_default()
                .push(procedural.definition());
        }
    }

    let mut used_surfaces: Membership<&SurfaceId> = Membership::default();
    let mut used_curves: Membership<&CurveId> = Membership::default();
    let mut pending_surfaces: Vec<&SurfaceId> =
        ir.geometry.faces.iter().map(|face| &face.surface).collect();
    let mut pending_curves: Vec<&CurveId> =
        ir.geometry.edges.iter().filter_map(Edge::curve).collect();
    loop {
        if let Some(surface) = pending_surfaces.pop() {
            if !used_surfaces.insert(surface) {
                continue;
            }
            for definition in surface_constructions.get(surface).into_iter().flatten() {
                match definition {
                    ProceduralSurfaceDefinition::Offset(offset) => {
                        pending_surfaces.push(offset.support());
                    }
                    ProceduralSurfaceDefinition::Blend(blend) => {
                        pending_surfaces.extend(
                            blend
                                .supports()
                                .iter()
                                .flatten()
                                .map(|support| &support.surface),
                        );
                        pending_curves.extend(blend.spine());
                    }
                    _ => {}
                }
            }
        } else if let Some(curve) = pending_curves.pop() {
            if !used_curves.insert(curve) {
                continue;
            }
            for definition in curve_constructions.get(curve).into_iter().flatten() {
                let sides = match definition {
                    ProceduralCurveDefinition::Intersection { context, .. } => context.sides(),
                    ProceduralCurveDefinition::SurfaceCurve { family, .. } => {
                        family.context().sides()
                    }
                    _ => continue,
                };
                pending_surfaces.extend(sides.iter().filter_map(|side| side.surface.as_ref()));
            }
        } else {
            break;
        }
    }
    (
        used_surfaces.into_iter().cloned().collect(),
        used_curves.into_iter().cloned().collect(),
    )
}

/// Drop unknown surface and curve carriers that no emission or construction uses.
pub(crate) fn prune_unreferenced_unknown_carriers(ir: &mut CadIr) {
    let (used_surfaces, used_curves) = used_carriers(ir);
    ir.geometry.surfaces.retain(|surface| {
        !matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        ) || used_surfaces.contains(&surface.id)
    });
    ir.geometry.curves.retain(|curve| {
        !matches!(
            curve.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
        ) || used_curves.contains(&curve.id)
    });
}

/// The carriers [`prune_unreferenced_carriers`] dropped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PrunedCarriers {
    /// Surface carriers no face or construction references.
    pub surfaces: usize,
    /// Curve carriers no edge or construction references.
    pub curves: usize,
}

/// Drop every surface and curve carrier that no face, edge, retained
/// construction, carrier geometry, or unknown-record link references, with
/// the procedural constructions no retained carrier owns, until no further
/// carrier drops.
///
/// # Errors
///
/// Propagates the nesting refusal of the reference walk.
pub fn prune_unreferenced_carriers(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    unknowns: &[cadmpeg_ir::unknown::UnknownRecord],
) -> Result<PrunedCarriers, CodecError> {
    use cadmpeg_ir::schema::rewrite::typed::RewriteIdentities;
    let geometry = &ir.geometry;
    let (surfaces, curves) = (geometry.surfaces.len(), geometry.curves.len());
    // The slots are the surfaces, the curves, the procedural surfaces and the
    // procedural curves, in that order.
    let total =
        surfaces + curves + geometry.procedural_surfaces.len() + geometry.procedural_curves.len();
    let mut keep = ctx.alloc_filled(total, true, "prune unreferenced carriers")?;
    let mut references = ctx.alloc_filled(total, 0_usize, "count carrier references")?;
    {
        let slot_by_id: Lookup<&str, usize> = geometry
            .surfaces
            .iter()
            .map(|item| item.id.as_str())
            .chain(geometry.curves.iter().map(|item| item.id.as_str()))
            .chain(
                geometry
                    .procedural_surfaces
                    .iter()
                    .map(|item| item.id.as_str()),
            )
            .chain(
                geometry
                    .procedural_curves
                    .iter()
                    .map(|item| item.id.as_str()),
            )
            .enumerate()
            .map(|(slot, id)| (id, slot))
            .collect();
        // Slot `n` references `targets[ends[n - 1]..ends[n]]`.
        let mut targets: Vec<usize> = Vec::new();
        let mut ends: Vec<usize> = Vec::with_capacity(total);
        let count = std::cell::Cell::new(0);
        let mut visit = |id: &str| {
            if let Some(&slot) = slot_by_id.get(id) {
                targets.push(slot);
                count.set(targets.len());
            }
            Ok(())
        };
        for surface in &geometry.surfaces {
            surface
                .geometry
                .visit_identity_references(ctx, &mut visit)?;
            ends.push(count.get());
        }
        for curve in &geometry.curves {
            curve.geometry.visit_identity_references(ctx, &mut visit)?;
            ends.push(count.get());
        }
        for procedural in &geometry.procedural_surfaces {
            procedural
                .definition()
                .visit_identity_references(ctx, &mut visit)?;
            ends.push(count.get());
        }
        for procedural in &geometry.procedural_curves {
            procedural
                .definition()
                .visit_identity_references(ctx, &mut visit)?;
            ends.push(count.get());
        }

        let roots = geometry
            .faces
            .iter()
            .map(|face| face.surface.as_str())
            .chain(
                geometry
                    .edges
                    .iter()
                    .filter_map(|edge| Some(edge.curve()?.as_str())),
            )
            .chain(
                unknowns
                    .iter()
                    .flat_map(|record| record.links().iter().map(AsRef::as_ref)),
            );
        for &slot in roots.filter_map(|id| slot_by_id.get(id)).chain(&targets) {
            references[slot] += 1;
        }
        let mut dropped: Vec<usize> = (0..total).filter(|&slot| references[slot] == 0).collect();
        while let Some(slot) = dropped.pop() {
            keep[slot] = false;
            let start = slot.checked_sub(1).map_or(0, |previous| ends[previous]);
            for &target in &targets[start..ends[slot]] {
                references[target] -= 1;
                if references[target] == 0 {
                    dropped.push(target);
                }
            }
        }
    }
    let mut keep = keep.into_iter();
    let mut kept = || keep.next().unwrap_or(true);
    ir.geometry.surfaces.retain(|_| kept());
    ir.geometry.curves.retain(|_| kept());
    ir.geometry.procedural_surfaces.retain(|_| kept());
    ir.geometry.procedural_curves.retain(|_| kept());
    Ok(PrunedCarriers {
        surfaces: surfaces - ir.geometry.surfaces.len(),
        curves: curves - ir.geometry.curves.len(),
    })
}

/// End-pole gap, as a fraction of the polygon's length, below which a control polygon is closed.
const CLOSED_POLYGON_GAP: f64 = 1.0e-6;

/// Whether `start` lies after `end` along an open spline. The control polygon stays close to the
/// spline, and the position of a point along the polygon needs no evaluation of the curve.
fn open_spline_runs_from_end_to_start(
    geometry: &CurveGeometry,
    start: Point3,
    end: Point3,
) -> bool {
    let Some(SolvedCurveGeometry::Nurbs(nurbs)) = geometry.solved() else {
        return false;
    };
    let poles = nurbs.pole_rows().raw_points();
    let (Some(first), Some(last)) = (poles.first(), poles.last()) else {
        return false;
    };
    let length = poles
        .windows(2)
        .map(|pair| pair[0].distance(pair[1]))
        .sum::<f64>();
    // A curve that closes on itself has a seam, so the order of two positions says nothing.
    if first.distance(*last) <= length * CLOSED_POLYGON_GAP {
        return false;
    }
    match (
        polygon_position(&poles, start),
        polygon_position(&poles, end),
    ) {
        (Some(from), Some(to)) => to < from,
        _ => false,
    }
}

/// The distance along a control polygon of the polygon point nearest to `point`.
fn polygon_position(poles: &[Point3], point: Point3) -> Option<f64> {
    let mut walked = 0.0;
    let mut nearest: Option<(f64, f64)> = None;
    for pair in poles.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let span = cadmpeg_ir::math::Vector3::new(b.x - a.x, b.y - a.y, b.z - a.z);
        let arm = cadmpeg_ir::math::Vector3::new(point.x - a.x, point.y - a.y, point.z - a.z);
        let length = span.norm();
        let along = if length > 0.0 {
            (arm.dot(span) / (length * length)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let foot = Point3::new(
            a.x + span.x * along,
            a.y + span.y * along,
            a.z + span.z * along,
        );
        let distance = foot.distance(point);
        if nearest.is_none_or(|(best, _)| distance < best) {
            nearest = Some((distance, walked + length * along));
        }
        walked += length;
    }
    nearest.map(|(_, position)| position)
}

/// Retain only the provenance and exactness entries whose identity is live.
pub fn retain_live_annotations(
    ir: &CadIr,
    unknowns: &[UnknownRecord],
    annotations: &mut cadmpeg_ir::Annotations,
) {
    let unknowns = unknowns
        .iter()
        .map(|unknown| unknown.id().as_str())
        .collect::<Membership<_>>();
    annotations.retain_records_of(ir, |id| unknowns.contains(id));
}

/// Retain the unknown-record links that name a live carrier.
///
/// # Errors
///
/// Returns [`CodecError`] when the annotation builder refuses a derivation.
pub(crate) fn retain_live_unknown_links(
    ir: &CadIr,
    unknowns: &mut [UnknownRecord],
    annotations: &mut AnnotationBuilder,
    projection: &dyn EmittedProjectionHost,
) -> Result<(), cadmpeg_core::CodecError> {
    let mut ids = Membership::default();
    for entity in &ir.geometry.surfaces {
        ids.insert(entity.id.as_str());
    }
    for entity in &ir.geometry.curves {
        ids.insert(entity.id.as_str());
    }
    for entity in &ir.geometry.pcurves {
        ids.insert(entity.id.as_str());
    }
    for entity in &ir.geometry.procedural_surfaces {
        ids.insert(entity.id.as_str());
    }
    for entity in &ir.geometry.procedural_curves {
        ids.insert(entity.id.as_str());
    }
    for unknown in unknowns.iter_mut() {
        unknown
            .links_mut()
            .retain(|link| ids.contains(link.as_str()));
        if !unknown.links().is_empty() {
            write_fields(
                annotations,
                projection,
                XtProjectionSite::RetainedStream,
                unknown.id(),
            )?;
        }
    }
    Ok(())
}

/// Emit a point-only body when the model states points and no body topology.
///
/// # Errors
///
/// Returns [`CodecError`] when a derived identity leaves the identity grammar.
pub(crate) fn finalize_point_topology(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    host: &XtProjectionHost<'_>,
) -> Result<(), CodecError> {
    let referenced_points: Membership<&str> = ir
        .geometry
        .vertices
        .iter()
        .map(|vertex| vertex.point.as_str())
        .collect();
    if !ir.geometry.bodies.is_empty() {
        ir.geometry
            .points
            .retain(|point| referenced_points.contains(point.id.as_str()));
        return Ok(());
    }

    if ir.geometry.points.is_empty() {
        return Ok(());
    }

    let derived = host.profiles.identity.scope(XtScopeRole::Derived)?;
    let body_id: BodyId = derived.id_from_display_kind(
        host.profiles
            .identity
            .kind(XtIdentityKind::DerivedPointBody),
        0,
    )?;
    let region_id: RegionId = derived.id_from_display_kind(
        host.profiles
            .identity
            .kind(XtIdentityKind::DerivedPointRegion),
        0,
    )?;
    let shell_id: ShellId = derived.id_from_display_kind(
        host.profiles
            .identity
            .kind(XtIdentityKind::DerivedPointShell),
        0,
    )?;
    let stream = host.container_stream.clone();
    for id in [
        cadmpeg_ir::annotations::AnnotationKey::from(&body_id),
        (&region_id).into(),
        (&shell_id).into(),
    ] {
        annotations.note(
            &id,
            &stream,
            0,
            Some(
                host.profiles
                    .annotation
                    .label(XtAnnotationSite::DerivedPointTopology),
            ),
        );
        write_exactness(
            annotations,
            host.projection,
            XtProjectionSite::DerivedPointTopology,
            id,
        );
    }

    let mut free_vertices = Vec::new();

    for (index, point) in ir.geometry.points.iter().enumerate() {
        let vertex_id: VertexId = derived.id_from_display_kind(
            host.profiles
                .identity
                .kind(XtIdentityKind::DerivedPointVertex),
            index,
        )?;
        annotations.note(
            &vertex_id,
            &stream,
            0,
            Some(
                host.profiles
                    .annotation
                    .label(XtAnnotationSite::DerivedPointTopology),
            ),
        );
        write_exactness(
            annotations,
            host.projection,
            XtProjectionSite::DerivedPointTopology,
            &vertex_id,
        );
        ir.geometry.vertices.push(Vertex {
            id: vertex_id.clone(),
            point: point.id.clone(),
            tolerance: None,
        });
        free_vertices.push(vertex_id);
    }

    if free_vertices.is_empty() {
        return Ok(());
    }
    ir.geometry.shells.push(Shell::with_members(
        shell_id.clone(),
        region_id.clone(),
        Vec::new(),
        free_vertices,
    ));
    ir.geometry
        .regions
        .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
    ir.geometry.bodies.push(Body {
        id: body_id,
        kind: BodyKind::General,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    Ok(())
}

/// One emitted shell of a host that states partial hierarchies: its id, the
/// key its component pieces extend, and the FACE records it lists.
type HierarchyShell = (ShellId, String, Vec<u32>);

/// Where the body of a derived hierarchy takes its kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DerivedBodyKind {
    /// The BODY records that a REGION names agree on this kind.
    Agreed(BodyKind),
    /// The BODY records that a REGION names state more than one kind, so the
    /// body is classified from its faces.
    Disagree,
    /// No REGION names a BODY record, so the body is classified from its
    /// faces.
    Absent,
}

/// Whether a FACE that names no loop covers the whole of `geometry`: a
/// surface with no boundary, or a mesh, whose triangles bound it.
fn loopless_whole_surface(geometry: &SurfaceGeometry) -> bool {
    match geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) => {
            surface.u_periodic() && surface.v_periodic()
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(_)) => true,
        _ => closed_surface(geometry),
    }
}

/// Whether the stored ownership records link every admitted face to a body.
/// Where the face's SHELL names a stored REGION that names a stored BODY, the
/// SHELL names that BODY or no body. Otherwise the SHELL names a body, whose
/// record `stored_body` requires.
fn faces_link_to_bodies(
    graph: &Graph,
    faces_by_shell: &BTreeMap<u32, Vec<u32>>,
    stored_body: bool,
) -> bool {
    let links = |body: Option<u32>| {
        body.is_some_and(|body| !stored_body || graph.get(NodeKind::Body, body).is_some())
    };
    faces_by_shell.keys().all(|&shell_xmt| {
        let Some(fields) = graph
            .get(NodeKind::Shell, shell_xmt)
            .and_then(Node::shell_fields)
        else {
            return false;
        };
        let shell_body = fields.body.map(u32::from);
        match fields
            .region
            .map(u32::from)
            .filter(|&region| graph.get(NodeKind::Region, region).is_some())
        {
            Some(region) => match graph.region_body(region) {
                Some(body) => shell_body.is_none_or(|shell_body| shell_body == body),
                None => !stored_body && links(shell_body),
            },
            None => links(shell_body),
        }
    })
}

/// Emit one derived body, region, and shell `0` that holds every admitted
/// face of a stream whose stored ownership records do not link its faces to
/// a body, and return the body.
fn emit_derived_hierarchy(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    (scope, host): (&XtIdScope, &XtProjectionHost<'_>),
    (shape_shells, faces_by_shell): (&[&Node], &BTreeMap<u32, Vec<u32>>),
    (shells, hierarchy_shells): (&mut BTreeMap<u32, ShellId>, &mut Vec<HierarchyShell>),
    graph: &Graph,
) -> Result<BodyId, CodecError> {
    let kind = |kind| host.profiles.identity.kind(kind);
    let body: BodyId = scope.id_from_display_kind(kind(XtIdentityKind::Body), 0)?;
    let region: RegionId = scope.id_from_display_kind(kind(XtIdentityKind::Region), 0)?;
    let shell: ShellId = scope.id_from_display_kind(kind(XtIdentityKind::Shell), 0)?;
    annotations.exactness(&body, cadmpeg_ir::Exactness::Derived);
    annotations.exactness(&region, cadmpeg_ir::Exactness::Derived);
    annotations.exactness(&shell, cadmpeg_ir::Exactness::Derived);
    let mut listed = Vec::new();
    for node in shape_shells {
        listed.extend(graph.shell_face_xmts(node).unwrap_or_default());
    }
    for &shell_xmt in faces_by_shell.keys() {
        shells.insert(shell_xmt, shell.clone());
    }
    ir.geometry
        .shells
        .push(Shell::new(shell.clone(), region.clone()));
    ir.geometry
        .regions
        .push(Region::new(region, body.clone(), vec![shell.clone()]));
    ir.geometry.bodies.push(Body {
        id: body.clone(),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    hierarchy_shells.push((shell, "0".to_owned(), listed));
    Ok(body)
}

/// Split each shell of `hierarchy_shells` into the edge-connected pieces of
/// its faces, the first keeping the shell and each later piece a
/// `<key>.component-<ordinal>` shell, mark each piece of a shell that lists a
/// FACE record the projection does not state as not stating its members, and
/// leave the shells of a region that holds more than one unclassified.
///
/// A shell that holds a partial face does not state all the neighbours of
/// that face, so it is not split.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] when a minted identity does not admit.
fn split_partial_hierarchy(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    (scope, host): (&XtIdScope, &XtProjectionHost<'_>),
    hierarchy_shells: &[HierarchyShell],
    derived: bool,
) -> Result<(), CodecError> {
    let stated_faces: BTreeSet<&FaceId> = ir.geometry.faces.iter().map(|face| &face.id).collect();
    let mut lost_shells = BTreeSet::new();
    for (shell, _, listed) in hierarchy_shells {
        for &xmt in listed {
            let face: FaceId = scope
                .id_from_display_kind(host.profiles.identity.kind(XtIdentityKind::Face), xmt)?;
            if !stated_faces.contains(&face) {
                lost_shells.insert(shell.clone());
                break;
            }
        }
    }
    let any_lost = !lost_shells.is_empty();
    let components = shell_face_components(ir, hierarchy_shells);
    let mut source_of: BTreeMap<ShellId, ShellId> = BTreeMap::new();
    let mut pieces_of: BTreeMap<ShellId, Vec<ShellId>> = BTreeMap::new();
    let mut face_pieces: BTreeMap<FaceId, ShellId> = BTreeMap::new();
    let shell_regions: BTreeMap<ShellId, RegionId> = ir
        .geometry
        .shells
        .iter()
        .map(|shell| (shell.id.clone(), shell.region.clone()))
        .collect();
    for (shell, key, _) in hierarchy_shells {
        let Some(shell_components) = components.get(shell) else {
            continue;
        };
        let mut pieces = vec![shell.clone()];
        for (ordinal, faces) in shell_components.iter().enumerate().skip(1) {
            let piece: ShellId = scope.id_from_display_kind(
                host.profiles.identity.kind(XtIdentityKind::Shell),
                format_args!("{key}.component-{ordinal}"),
            )?;
            annotations.exactness(&piece, cadmpeg_ir::Exactness::Derived);
            for face in faces {
                face_pieces.insert(face.clone(), piece.clone());
            }
            let region = shell_regions
                .get(shell)
                .cloned()
                .ok_or_else(|| CodecError::malformed("a split XT shell has no region"))?;
            ir.geometry.shells.push(Shell::new(piece.clone(), region));
            source_of.insert(piece.clone(), shell.clone());
            pieces.push(piece);
        }
        if pieces.len() > 1 {
            pieces_of.insert(shell.clone(), pieces);
        }
    }
    for face in &mut ir.geometry.faces {
        if let Some(piece) = face_pieces.get(&face.id) {
            face.shell = piece.clone();
        }
    }
    for emitted in &mut ir.geometry.shells {
        let source = source_of.get(&emitted.id).unwrap_or(&emitted.id);
        if lost_shells.contains(source) || (derived && any_lost) {
            emitted.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        }
    }
    let partial_shells: BTreeSet<&ShellId> =
        hierarchy_shells.iter().map(|(shell, _, _)| shell).collect();
    for region in &mut ir.geometry.regions {
        let stated: Vec<ShellId> = region.stated_shells().cloned().collect();
        if !stated.iter().any(|shell| partial_shells.contains(shell)) {
            continue;
        }
        let mut shells = Vec::new();
        for shell in stated {
            match pieces_of.get(&shell) {
                Some(pieces) => shells.extend(pieces.iter().cloned()),
                None => shells.push(shell),
            }
        }
        if shells.len() > 1 {
            region.set_shells(Vec::new());
            region.unstated = Some(cadmpeg_ir::topology::RegionUnstated::Unclassified { shells });
        } else {
            region.set_shells(shells);
        }
    }
    Ok(())
}

/// The faces of each shell of `hierarchy_shells` grouped into the pieces
/// their shared edges connect, each sorted by id, in the order of their first
/// face. A shell that holds a partial face is one piece.
fn shell_face_components(
    ir: &CadIr,
    hierarchy_shells: &[HierarchyShell],
) -> BTreeMap<ShellId, Vec<Vec<FaceId>>> {
    let wanted: BTreeSet<&ShellId> = hierarchy_shells.iter().map(|(shell, _, _)| shell).collect();
    let mut shell_faces: BTreeMap<&ShellId, Vec<&Face>> = BTreeMap::new();
    for face in &ir.geometry.faces {
        if wanted.contains(&face.shell) {
            shell_faces.entry(&face.shell).or_default().push(face);
        }
    }
    let face_shells: BTreeMap<&FaceId, &ShellId> = shell_faces
        .iter()
        .flat_map(|(shell, faces)| faces.iter().map(move |face| (&face.id, *shell)))
        .collect();
    let loop_faces: BTreeMap<&LoopId, &FaceId> = ir
        .geometry
        .loops
        .iter()
        .filter(|loop_| face_shells.contains_key(&loop_.face))
        .map(|loop_| (&loop_.id, &loop_.face))
        .collect();
    let mut faces_by_edge: BTreeMap<&EdgeId, BTreeSet<&FaceId>> = BTreeMap::new();
    for coedge in &ir.geometry.coedges {
        if let Some(face) = loop_faces.get(&coedge.owner_loop) {
            faces_by_edge.entry(&coedge.edge).or_default().insert(*face);
        }
    }
    let mut neighbors: BTreeMap<&FaceId, BTreeSet<&FaceId>> = BTreeMap::new();
    for edge_faces in faces_by_edge.values() {
        for &face in edge_faces {
            let adjacent = neighbors.entry(face).or_default();
            adjacent.extend(edge_faces.iter().copied().filter(|other| {
                *other != face && face_shells.get(other) == face_shells.get(&face)
            }));
        }
    }
    let mut components = BTreeMap::new();
    for (shell, candidates) in shell_faces {
        if candidates.iter().any(|face| face.loops.is_partial()) {
            let mut component: Vec<FaceId> =
                candidates.iter().map(|face| face.id.clone()).collect();
            component.sort();
            components.insert(shell.clone(), vec![component]);
            continue;
        }
        let mut assigned = BTreeSet::new();
        let mut pieces = Vec::new();
        for face in &candidates {
            if !assigned.insert(&face.id) {
                continue;
            }
            let mut component = Vec::new();
            let mut pending = vec![&face.id];
            while let Some(current) = pending.pop() {
                component.push(current.clone());
                for &neighbor in neighbors.get(current).into_iter().flatten() {
                    if assigned.insert(neighbor) {
                        pending.push(neighbor);
                    }
                }
            }
            component.sort();
            pieces.push(component);
        }
        components.insert(shell.clone(), pieces);
    }
    components
}

/// Classify every body from its shell members and coedge uses.
///
/// A body with wire edges or free vertices is a wire body, or a general body
/// when it also has faces. Any other body is a solid when every edge it uses
/// has two coedge uses, or when it uses no edge and each of its faces lies
/// on a closed surface and states no loop other than vertex loops. Any other
/// body is a sheet.
pub(crate) fn classify_body_kinds(ir: &mut CadIr) {
    let body_count = ir.geometry.bodies.len();
    let mut body_indices: Lookup<&str, usize> =
        Lookup::with_capacity_and_hasher(body_count, cadmpeg_ir::index::FastBuildHasher::default());
    for (idx, body) in ir.geometry.bodies.iter().enumerate() {
        body_indices.insert(body.id.as_str(), idx);
    }
    let mut region_bodies: Lookup<&str, usize> = Lookup::with_capacity_and_hasher(
        ir.geometry.regions.len(),
        cadmpeg_ir::index::FastBuildHasher::default(),
    );
    for region in &ir.geometry.regions {
        if let Some(&body) = body_indices.get(region.body.as_str()) {
            region_bodies.insert(region.id.as_str(), body);
        }
    }
    let mut shell_bodies: Lookup<&str, usize> = Lookup::with_capacity_and_hasher(
        ir.geometry.shells.len(),
        cadmpeg_ir::index::FastBuildHasher::default(),
    );
    let mut wire_bodies = vec![false; ir.geometry.bodies.len()];
    let mut faced_bodies = vec![false; ir.geometry.bodies.len()];
    let mut faced_shells: Membership<&str> = Membership::with_capacity_and_hasher(
        ir.geometry.faces.len(),
        cadmpeg_ir::index::FastBuildHasher::default(),
    );
    for face in &ir.geometry.faces {
        faced_shells.insert(face.shell.as_str());
    }
    for shell in &ir.geometry.shells {
        if let Some(&body) = region_bodies.get(shell.region.as_str()) {
            shell_bodies.insert(shell.id.as_str(), body);
            if shell.wire_edges().next().is_some() || shell.free_vertices().next().is_some() {
                wire_bodies[body] = true;
            }
            if faced_shells.contains(shell.id.as_str()) {
                faced_bodies[body] = true;
            }
        }
    }
    let mut face_bodies: Lookup<&str, usize> = Lookup::with_capacity_and_hasher(
        ir.geometry.faces.len(),
        cadmpeg_ir::index::FastBuildHasher::default(),
    );
    let mut open_bodies = vec![false; ir.geometry.bodies.len()];
    let mut surfaces: Lookup<&str, &SurfaceGeometry> = Lookup::with_capacity_and_hasher(
        ir.geometry.surfaces.len(),
        cadmpeg_ir::index::FastBuildHasher::default(),
    );
    for surface in &ir.geometry.surfaces {
        surfaces.insert(surface.id.as_str(), &surface.geometry);
    }
    let mut vertex_loops: Membership<&str> = Membership::with_capacity_and_hasher(
        ir.geometry.loops.len(),
        cadmpeg_ir::index::FastBuildHasher::default(),
    );
    for loop_ in &ir.geometry.loops {
        if matches!(
            loop_.boundary,
            cadmpeg_ir::topology::LoopBoundary::Vertex { .. }
        ) {
            vertex_loops.insert(loop_.id.as_str());
        }
    }
    for face in &ir.geometry.faces {
        if let Some(&body) = shell_bodies.get(face.shell.as_str()) {
            face_bodies.insert(face.id.as_str(), body);
            let closed = face
                .loops
                .stated()
                .all(|loop_| vertex_loops.contains(loop_.as_str()))
                && surfaces
                    .get(face.surface.as_str())
                    .is_some_and(|geometry| closed_surface(geometry));
            if !closed {
                open_bodies[body] = true;
            }
        }
    }
    let mut loop_bodies: Lookup<&str, usize> = Lookup::with_capacity_and_hasher(
        ir.geometry.loops.len(),
        cadmpeg_ir::index::FastBuildHasher::default(),
    );
    for loop_ in &ir.geometry.loops {
        if let Some(&body) = face_bodies.get(loop_.face.as_str()) {
            loop_bodies.insert(loop_.id.as_str(), body);
        }
    }
    let mut edge_uses: Vec<Lookup<&str, usize>> = (0..body_count)
        .map(|_| Lookup::with_hasher(cadmpeg_ir::index::FastBuildHasher::default()))
        .collect();
    for coedge in &ir.geometry.coedges {
        let Some(&body) = loop_bodies.get(coedge.owner_loop.as_str()) else {
            continue;
        };
        *edge_uses[body].entry(coedge.edge.as_str()).or_insert(0) += 1;
    }
    for (idx, body) in ir.geometry.bodies.iter_mut().enumerate() {
        body.kind = if wire_bodies[idx] {
            if faced_bodies[idx] {
                BodyKind::General
            } else {
                BodyKind::Wire
            }
        } else if !edge_uses[idx].is_empty()
            && edge_uses[idx].values().all(|use_count| *use_count == 2)
            || (faced_bodies[idx] && !open_bodies[idx] && edge_uses[idx].is_empty())
        {
            BodyKind::Solid
        } else {
            BodyKind::Sheet
        };
    }
}

/// Whether `geometry` bounds a region without a boundary curve: a sphere, a
/// torus, or a polygonal surface whose every triangle side joins exactly two
/// triangles.
pub(crate) fn closed_surface(geometry: &SurfaceGeometry) -> bool {
    match geometry {
        SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Sphere(_) | SolvedSurfaceGeometry::Torus(_),
        ) => true,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(polygonal)) => {
            let mut sides: BTreeMap<(u32, u32), usize> = BTreeMap::new();
            for triangle in polygonal.triangles() {
                for (start, end) in [
                    (triangle[0], triangle[1]),
                    (triangle[1], triangle[2]),
                    (triangle[2], triangle[0]),
                ] {
                    *sides.entry((start.min(end), start.max(end))).or_default() += 1;
                }
            }
            !sides.is_empty() && sides.values().all(|count| *count == 2)
        }
        _ => false,
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

#[cfg(test)]
mod tests;
