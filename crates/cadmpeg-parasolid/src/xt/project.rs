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

use crate::precision::MM_PER_METRE;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::carrier_ends::curve_end_allowance;
use cadmpeg_ir::eval::degree_one::DegreeOneSpline;
use cadmpeg_ir::eval::edge_range::{canonical_periodic_range, seam_allowance, within_domain};
use cadmpeg_ir::eval::end_order::{EndMisses, EndOrder};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::nurbs::nurbs_pcurve_parameter_domain;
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
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::scalar::{FinitePoint3, IncreasingParameterInterval};
use cadmpeg_ir::topology::edge_balance::Boundaries;
use cadmpeg_ir::topology::owners::curves_of_edges;
use cadmpeg_ir::topology::shell_components::{Join, ShellArenas};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, Face, Loop, Point, Region, Shell, Vertex,
};
use cadmpeg_ir::unknown::part::Cause;
use cadmpeg_ir::{AnnotationBuilder, SourceObjectAssociation};
use std::collections::{BTreeMap, BTreeSet, HashMap};

type Lookup<K, V> = HashMap<K, V, cadmpeg_ir::identity_hash::FastBuildHasher>;
type Membership<K> = std::collections::HashSet<K, cadmpeg_ir::identity_hash::FastBuildHasher>;

use super::carrier::geometry_work::GeometryWorkBudget;
use super::carrier::pcurves::{
    attach_tolerant_edge_intersections_with_budget, check_fin_endpoints,
    complete_exact_boundary_intersection_pcurves_with_budget,
    complete_tolerant_intersection_pcurves_from_serialized_branches_for_stream_with_budget,
    ordered_parameter_range, pcurve_closes_on_ring,
    pcurve_matches_edge_range_with_index_and_budget, pcurve_parameter_range, DeferredFinPcurve,
    EndpointWitnesses, IntersectionEntityStarts, IntersectionIncidenceIndex, PcurveEndpointCheck,
    TransferBudget,
};
use super::carrier::support_uv::{blend_check_reads_incomplete_lane, CompletionLedger};
use super::carrier::SurfaceRefusal;
use super::emitted::carrier::LINEAR_RESOLUTION_MM;
use super::emitted::evaluate::analytic_surface_foot;
use super::emitted::project::seams::{pole_allowance, sphere_poles};
use super::give_up::{PartStream, PendingParts};
use super::identity::{XtAnnotationSite, XtIdScope, XtIdentityKind, XtProfiles, XtScopeRole};
use super::issue::{
    EdgeRangeSource, TrimFailure, UnresolvedRangeReason, XtCarrierCensus, XtLoss, XtProjectIssue,
};
use super::node_kind::NodeKind;
use super::policy::{
    label_for, write_exactness, write_fields, EmittedProjectionHost, XtProjectionSite,
};
use super::topology::{
    FaceFields, FaceLoopFailure, Graph, Node, OffsetSurface, SurfaceCurve, TrimmedCurve,
};
use crate::geometry::Refusal;
use left_out::LeftOut;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChainCutLoops {
    Drop,
    Keep,
}

#[derive(Clone)]
pub(crate) struct XtProjectionHost<'a> {
    pub(crate) profiles: XtProfiles<'a>,
    pub(crate) projection: &'a dyn EmittedProjectionHost,
    pub(crate) container_stream: StreamHandle,
    pub(crate) chart_edge_tolerance: bool,
    pub(crate) ring_partners: RingPartners,
    pub(crate) unpaired_fin_link: super::topology::UnpairedFinLink,
    pub(crate) dummy_fin_end: super::topology::DummyFinEnd,
    pub(crate) derive_intersection_lanes: bool,
    pub(crate) stored_ownership: bool,
    pub(crate) chain_cut_loops: ChainCutLoops,
}

mod left_out;

const EPS_EMIT_CANONICAL_TRIM_RANGE_E6: f64 = 1.0e-6;

const OFF_CHART_TOLERANCE_MARGIN: f64 = 1.0e-9;

type IntersectionPcurveIndex =
    BTreeMap<(CurveId, SurfaceId), (PcurveGeometry, [f64; 2], Option<FitTolerance>)>;

struct PendingFace {
    xmt: u32,
    id: FaceId,
    shell: ShellId,
    surface: SurfaceId,
    sense: cadmpeg_ir::topology::Sense,
    tolerance: Option<cadmpeg_ir::scalar::PositiveLength>,
}

pub(crate) struct TopologyStream<'inputs> {
    pub(crate) stream_index: usize,
    pub(crate) graph: &'inputs Graph,
    pub(crate) points: &'inputs BTreeMap<u32, PointId>,
    pub(crate) surfaces: &'inputs BTreeMap<u32, SurfaceId>,
    pub(crate) refused_carriers: &'inputs BTreeMap<u32, Identity>,
    pub(crate) framed: &'inputs BTreeSet<u32>,
    pub(crate) curves: &'inputs BTreeMap<u32, CurveId>,
    pub(crate) reversed_curves: &'inputs BTreeSet<u32>,
    pub(crate) pcurves: &'inputs BTreeMap<u32, PcurveId>,
    pub(crate) pcurve_supports: &'inputs BTreeMap<u32, SurfaceId>,
    pub(crate) trimmed_curves: &'inputs [TrimmedCurve],
    pub(crate) surface_curves: &'inputs [SurfaceCurve],
    pub(crate) trim_ranges: &'inputs BTreeMap<u32, [f64; 2]>,
    pub(crate) extended_pcurve_domains: &'inputs BTreeMap<PcurveId, [f64; 2]>,
    pub(crate) chart_fit_tolerances: &'inputs BTreeMap<CurveId, f64>,
    pub(crate) source_stream: &'inputs cadmpeg_ir::annotations::StreamHandle,
    pub(crate) intersection_starts: IntersectionEntityStarts,
    pub(crate) procedural_start: usize,
    pub(crate) host: &'inputs XtProjectionHost<'inputs>,
}

pub(crate) struct TopologyBudgets<'inputs> {
    pub(crate) exact_transfer: &'inputs TransferBudget<'inputs>,
    pub(crate) completion_ledger: &'inputs CompletionLedger,
    pub(crate) adaptive_geometry: &'inputs GeometryWorkBudget<'inputs>,
    pub(crate) completion_geometry: &'inputs GeometryWorkBudget<'inputs>,
    pub(crate) fin_pcurve_check: &'inputs GeometryWorkBudget<'inputs>,
}

pub(crate) struct TopologyLosses<'losses> {
    pub(crate) issues: &'losses mut Vec<XtProjectIssue>,
    pub(crate) parts: &'losses mut PendingParts,
    pub(crate) part_stream: &'losses PartStream,
}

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

type DeferredFinCandidate = (EdgeId, SurfaceId, PcurveId, Option<[f64; 2]>, bool);

pub(crate) struct TopologyProjection {
    pub(crate) endpoint_witnesses: EndpointWitnesses,
    pub(crate) deferred_fin_pcurves: Vec<DeferredFinPcurve>,
    pub(crate) rejected_fin_pcurves: usize,
    pub(crate) edge_interval_losses: Vec<XtLoss>,
    pub(crate) ring_start_conflicts: Option<(usize, f64)>,
    pub(crate) dropped_pcurve_intervals: usize,
    pub(crate) derived_body: Option<BodyId>,
    pub(crate) chart_edges: BTreeMap<EdgeId, Option<cadmpeg_ir::scalar::PositiveLength>>,
}

#[derive(Debug, PartialEq)]
enum NoRangeReason {
    NoCurve {
        trim_stated: bool,
    },
    Trim {
        trim: TrimFailure,
        fallback: Option<UnresolvedRangeReason>,
    },
    Unresolved(UnresolvedRangeReason),
    UnboundedCurve,
}

#[derive(Debug, PartialEq)]
enum EdgeRangeAnswer {
    Stated([f64; 2]),
    OffChart {
        range: [f64; 2],
        gap: f64,
    },
    Derived([f64; 2]),
    Reanchored {
        range: [f64; 2],
        trim: TrimFailure,
        source: EdgeRangeSource,
    },
    Absent(NoRangeReason),
}

impl EdgeRangeAnswer {
    fn range(&self) -> Option<[f64; 2]> {
        match self {
            Self::Stated(range)
            | Self::OffChart { range, .. }
            | Self::Derived(range)
            | Self::Reanchored { range, .. } => Some(*range),
            Self::Absent(_) => None,
        }
    }

    fn is_derived(&self) -> bool {
        matches!(self, Self::Derived(_) | Self::Reanchored { .. })
    }

    fn into_loss(self, stream: usize, edge: EdgeId) -> Option<XtLoss> {
        match self {
            Self::Stated(_) | Self::Derived(_) => None,
            Self::OffChart { gap, .. } => Some(XtLoss::EdgeIntervalOffChart { stream, edge, gap }),
            Self::Reanchored { trim, source, .. } => Some(XtLoss::EdgeIntervalReanchored {
                stream,
                edge,
                trim,
                source,
            }),
            Self::Absent(NoRangeReason::NoCurve { trim_stated: true }) => {
                Some(XtLoss::EdgeIntervalCurveAbsent { stream, edge })
            }
            Self::Absent(NoRangeReason::Trim { trim, fallback }) => {
                Some(XtLoss::EdgeIntervalDropped {
                    stream,
                    edge,
                    trim,
                    fallback,
                })
            }
            Self::Absent(NoRangeReason::Unresolved(reason)) => {
                Some(XtLoss::EdgeIntervalUnresolved {
                    stream,
                    edge,
                    reason,
                })
            }
            Self::Absent(
                NoRangeReason::NoCurve { trim_stated: false } | NoRangeReason::UnboundedCurve,
            ) => None,
        }
    }
}

fn classify_no_curve(has_param_range: bool, trim_node_stated: bool) -> EdgeRangeAnswer {
    EdgeRangeAnswer::Absent(NoRangeReason::NoCurve {
        trim_stated: has_param_range || trim_node_stated,
    })
}

enum OrientedRangeOutcome {
    Resolved(EdgeRangeAnswer),
    /// Wait for the vertex-range pass; keep `domain_fallback` when a stated
    /// trim failed and the domain met the vertices in the forward direction.
    PendingDomain {
        trim_failed: Option<TrimFailure>,
        domain_fallback: Option<(TrimFailure, [f64; 2])>,
    },
}

fn classify_oriented_range(
    oriented: [f64; 2],
    reverse_edge: bool,
    reading: EdgeRangeReading,
    trim_stated: bool,
) -> OrientedRangeOutcome {
    match reading {
        EdgeRangeReading::Stated => {
            OrientedRangeOutcome::Resolved(EdgeRangeAnswer::Stated(oriented))
        }
        EdgeRangeReading::OffChart(gap) => {
            OrientedRangeOutcome::Resolved(EdgeRangeAnswer::OffChart {
                range: oriented,
                gap,
            })
        }
        EdgeRangeReading::Vertices => OrientedRangeOutcome::Resolved(if trim_stated {
            EdgeRangeAnswer::Reanchored {
                range: oriented,
                trim: TrimFailure::Missed,
                source: EdgeRangeSource::Vertices,
            }
        } else {
            EdgeRangeAnswer::Derived(oriented)
        }),
        EdgeRangeReading::Domain => {
            let trim = trim_stated.then_some(TrimFailure::Missed);
            if reverse_edge {
                OrientedRangeOutcome::Resolved(match trim {
                    Some(trim) => EdgeRangeAnswer::Reanchored {
                        range: oriented,
                        trim,
                        source: EdgeRangeSource::Domain,
                    },
                    None => EdgeRangeAnswer::Derived(oriented),
                })
            } else {
                OrientedRangeOutcome::PendingDomain {
                    trim_failed: trim,
                    domain_fallback: trim.map(|trim| (trim, oriented)),
                }
            }
        }
    }
}

enum EdgeRangeState {
    Resolved(EdgeRangeAnswer),
    Pending {
        trim_failed: Option<TrimFailure>,
        /// The domain range kept as fallback when a stated trim failed and the
        /// domain met the vertices in the forward direction.
        domain_fallback: Option<(TrimFailure, [f64; 2])>,
        nurbs_range_job: Option<usize>,
    },
}

struct PreparedEdge {
    xmt: u32,
    id: EdgeId,
    curve: Option<CurveId>,
    range_state: EdgeRangeState,
    start: VertexId,
    end: VertexId,
    against_source: bool,
    edge_tolerance: Option<cadmpeg_ir::scalar::PositiveLength>,
    stated_tolerance: Option<cadmpeg_ir::scalar::PositiveLength>,
}

struct EdgeRangeJob {
    curve_index: usize,
    ends: EdgeEnds,
}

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
    let mut procedural_admission = cadmpeg_ir::brep::procedural::ProceduralIndex::new(&ir.geometry);

    let &TopologyBudgets {
        exact_transfer: exact_transfer_budget,
        completion_ledger,
        adaptive_geometry: adaptive_geometry_budget,
        completion_geometry: completion_geometry_budget,
        fin_pcurve_check: fin_pcurve_check_budget,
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
        trimmed_curves,
        surface_curves,
        trim_ranges,
        extended_pcurve_domains,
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
                let mut omitted = BTreeSet::new();
                let mut next = failure;
                let mut completed = false;
                while let Some(loop_xmt) = next.ring_loop() {
                    if !omitted.insert(loop_xmt) {
                        break;
                    }
                    match graph.face_loop_rings_until(
                        *face_xmt,
                        &omitted,
                        host.unpaired_fin_link,
                        None,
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
                    match graph.face_loop_rings_until(
                        *face_xmt,
                        &omitted,
                        host.unpaired_fin_link,
                        Some(cut_loop),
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
        let decoded = graph.decoded_fin_of(*xmt);
        let fields = match decoded {
            Some(crate::xt::topology::DecodedFin::Edge(fields)) => Some(fields),
            _ => None,
        };
        if let Some(edge) = fields.and_then(|fields| fields.edge.map(u32::from)) {
            valid_edge_xmts.insert(edge);
        }
        {
            let partner_vertex = fields
                .filter(|fields| fields.other.is_some_and(|target| u32::from(target) > 1))
                .and_then(|fields| graph.fin_fields_of(u32::from(fields.other?)))
                .and_then(|fields| fields.vertex.map(u32::from));
            let vertex_loop_vertex = match decoded {
                Some(crate::xt::topology::DecodedFin::VertexLoop(fields)) => {
                    fields.vertex.map(u32::from)
                }
                _ => None,
            };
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
    let records = cadmpeg_ir::index::records::TopologyRecords::new(&ir.geometry);
    let geometry_of = |id: &SurfaceId| records.surfaces(id.as_str()).map(|item| &item.geometry);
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
        let untyped_stored = face_fields.surface.is_some_and(|xmt| {
            framed.contains(&u32::from(xmt))
                && geometry_of(surface).is_some_and(|geometry| {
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
                || !geometry_of(surface).is_some_and(loopless_whole_surface))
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

        ir.geometry
            .bodies
            .push(Body::new(id, cadmpeg_ir::topology::BodyKind::Solid));
    }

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
        ir.geometry.vertices.push(Vertex {
            tolerance,
            ..Vertex::new(vertex.clone(), point_ref.clone())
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
    let mut surface_indices: Lookup<SurfaceId, usize> = Lookup::with_capacity_and_hasher(
        ir.geometry.surfaces.len(),
        cadmpeg_ir::identity_hash::FastBuildHasher::default(),
    );
    for (index, surface) in ir.geometry.surfaces.iter().enumerate() {
        surface_indices.entry(surface.id.clone()).or_insert(index);
    }
    let mut procedural_curve_indices: Lookup<ProceduralCurveId, usize> =
        Lookup::with_capacity_and_hasher(
            ir.geometry.procedural_curves.len(),
            cadmpeg_ir::identity_hash::FastBuildHasher::default(),
        );
    for (index, procedural) in ir.geometry.procedural_curves.iter().enumerate() {
        procedural_curve_indices
            .entry(procedural.id.clone())
            .or_insert(index);
    }
    let mut curve_indices: Lookup<CurveId, usize> = Lookup::default();
    for (index, curve) in ir.geometry.curves.iter().enumerate() {
        if !curve_indices.contains_key(&curve.id) {
            curve_indices.insert(curve.id.clone(), index);
        }
    }
    let procedural_owners = ir.geometry.procedural_curve_owners();
    let mut procedural_curve_ids: Membership<CurveId> = Membership::default();
    let mut curve_cache_tolerances: Lookup<CurveId, f64> = Lookup::default();
    for procedural in &ir.geometry.procedural_curves {
        if let Some(owner) = procedural_owners.get(procedural.id.as_str()) {
            procedural_curve_ids.insert(owner.clone());
            if let Some(tolerance) = procedural.cache_fit_tolerance() {
                curve_cache_tolerances.insert(owner.clone(), tolerance.get());
            }
        }
    }
    let mut curve_point_cache = CurvePointCache::default();
    let mut vertex_needs: BTreeMap<VertexId, (NodeKind, u32)> = BTreeMap::new();
    let mut edge_interval_losses = Vec::new();
    let mut chart_edges = BTreeMap::new();
    let mut ring_start_conflicts = None;
    let mut dropped_pcurve_intervals = 0_usize;
    let mut edges: BTreeMap<u32, EdgeId> = BTreeMap::new();
    let mut edges_against_source: BTreeSet<u32> = BTreeSet::new();
    let mut prepared_edges = Vec::new();
    let mut range_jobs = Vec::new();
    let mut ring_vertices = None;
    let mut first_fins = None;
    let source_index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let trims = std::cell::OnceCell::new();
    let trims_by_xmt = || -> HashMap<u32, &TrimmedCurve> {
        trimmed_curves.iter().map(|trim| (trim.xmt, trim)).collect()
    };
    let surface_curve_index = std::cell::OnceCell::new();
    let surface_curves_by_xmt = || -> HashMap<u32, &SurfaceCurve> {
        surface_curves
            .iter()
            .map(|curve| (curve.xmt, curve))
            .collect()
    };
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
        let edge_curve_xmt = fields.curve.map(u32::from).filter(|xmt| *xmt > 1);
        let fin_curve = edge_curve_xmt
            .is_none()
            .then(|| {
                edge_fin_curve(graph, fin.xmt(), |xmt| {
                    curves.contains_key(&xmt) || pcurves.contains_key(&xmt)
                })
            })
            .flatten();
        let curve_xmt = edge_curve_xmt.or(fin_curve.map(|(_, xmt)| xmt));
        let curve = curve_xmt.and_then(|xmt| curves.get(&xmt)).cloned();
        let param_range = curve_xmt.and_then(|xmt| trim_ranges.get(&xmt)).copied();
        let closed_edge = graph.closed_null_fin_edge(fin.xmt());
        let synthesizes_start = closed_edge
            && (host.ring_partners == RingPartners::Optional
                || ring_partner_refusal(graph, fin.xmt(), &fin_fields).is_none());
        let trim_points = curve_xmt
            .filter(|_| synthesizes_start)
            .and_then(|xmt| trims.get_or_init(trims_by_xmt).get(&xmt))
            .and_then(|trim| {
                let original_miss = surface_curve_index
                    .get_or_init(surface_curves_by_xmt)
                    .get(&trim.state.basis())
                    .filter(|known| {
                        known
                            .state
                            .original()
                            .is_some_and(|xmt| curves.contains_key(&xmt))
                    })
                    .and_then(|known| decoded_tolerance(known.state.tolerance().get()));
                RingTrimPoints::new(trim, original_miss)
            });
        let mut procedural_start = None;
        let trim_node_stated =
            curve_xmt.is_some_and(|xmt| graph.get(NodeKind::TrimmedCurve, xmt).is_some());
        let trim_unbound = curve.is_some() && param_range.is_none() && trim_node_stated;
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
                    .map(cadmpeg_ir::scalar::FiniteVector::get)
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
                        let allowance = pole_allowance([
                            decoded_tolerance(fields.tolerance())
                                .map(cadmpeg_ir::scalar::PositiveLength::get),
                            *tolerance,
                        ]);
                        (Point3::distance(*position, pole) <= allowance).then_some(*position)
                    }
                    None => Some(pole),
                }
            });
            if synthesizes_start && pole.and_then(FinitePoint3::new).is_none() {
                if let Some((surface, pcurve, range, _)) = &lifted {
                    procedural_start = lifted_curve_point(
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
        // A null EDGE.curve states no curve sense: a carrier lifted from a
        // FIN.curve takes its direction from the FIN that names it.
        let lifted_sense = fin_curve
            .filter(|_| lifted.is_some() && pole.and_then(FinitePoint3::new).is_none())
            .and_then(|(owner, xmt)| {
                let trim = graph
                    .get(NodeKind::TrimmedCurve, xmt)
                    .and_then(|_| trim_ranges.get(&xmt));
                let runs_along_carrier = match trim {
                    Some([first, last]) => first < last,
                    None => {
                        curve_sense(graph, reversed_curves, xmt)
                            != Some(cadmpeg_ir::topology::Sense::Reversed)
                    }
                };
                let fin_forward =
                    graph.fin_fields_of(owner)?.sense == cadmpeg_ir::topology::Sense::Forward;
                Some(if fin_forward == runs_along_carrier {
                    cadmpeg_ir::topology::Sense::Forward
                } else {
                    cadmpeg_ir::topology::Sense::Reversed
                })
            });
        edge_inputs.push((
            node,
            fields,
            edge_id,
            fin,
            fin_fields,
            curve,
            param_range,
            closed_edge,
            (procedural_start, trim_points),
            trim_unbound,
            trim_node_stated,
            pole,
            lifted,
            lifted_sense,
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
        (procedural_start, trim_points),
        trim_unbound,
        trim_node_stated,
        pole,
        lifted,
        lifted_sense,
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
                ir.geometry.curves.push(Curve::new(
                    carrier.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
                        cadmpeg_ir::geometry::analytic::DegenerateCurve::new(point),
                    )),
                ));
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

                ir.geometry.curves.push(Curve::new(
                    carrier.clone(),
                    CurveGeometry::Procedural {
                        construction: construction.clone(),
                        cache: None,
                    },
                ));
                curve_indices.insert(carrier.clone(), ir.geometry.curves.len() - 1);

                let _attached = procedural_admission.add(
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
                                            ..IntcurveSupportSide::new()
                                        },
                                        IntcurveSupportSide::new(),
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
            let on_curve = match curve.as_ref().and_then(|curve| {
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
                    adaptive_geometry_budget.ctx,
                )?,
            };
            let allowed = [tolerance, trim_points.and_then(|trim| trim.original_miss)]
                .into_iter()
                .flatten()
                .map(cadmpeg_ir::scalar::PositiveLength::get)
                .fold(LINEAR_RESOLUTION_MM, f64::max)
                + curve
                    .as_ref()
                    .and_then(|curve| chart_fit_tolerances.get(curve))
                    .copied()
                    .unwrap_or(0.0);
            let position = on_curve.or_else(|| trim_points?.closed(allowed));
            if let (Some(points), Some(point)) = (trim_points, on_curve) {
                let gap = points.gap(point);
                if gap > allowed {
                    let (count, largest) = ring_start_conflicts.get_or_insert((0, gap));
                    *count += 1;
                    *largest = gap.max(*largest);
                }
            }
            match position {
                Some(position) => {
                    let vertex = synthesize_closed_edge_vertex(
                        ir,
                        annotations,
                        &ClosedEdge {
                            scope: &scope,
                            profiles: host.profiles,
                            projection: host.projection,
                            edge: (node.xmt(), node.pos()),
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
        let end_fin = fin_fields.opening_fin();
        let Some(end_fields) = graph.opening_fin_fields(&fin_fields) else {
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
        let sense = lifted_sense.or_else(|| {
            fields
                .curve
                .filter(|target| u32::from(*target) > 1)
                .map(u32::from)
                .and_then(|target| curve_sense(graph, reversed_curves, target))
        });
        let [mut start, mut end] = ends_along_curve(fin_fields.sense, sense, start, end);
        let mut against_source = sense == Some(cadmpeg_ir::topology::Sense::Reversed);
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
        let domain_range = curve.as_ref().and_then(|carrier| {
            let index = curve_indices.get(carrier).copied()?;
            let curve = ir.geometry.curves.get(index)?;
            curve
                .parameter_range
                .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
                .or_else(|| match curve.geometry.solved() {
                    Some(SolvedCurveGeometry::Nurbs(nurbs)) if !nurbs.periodic() => {
                        cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)
                            .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
                    }
                    _ => None,
                })
        });
        let mut edge_tolerance = decoded_tolerance(fields.tolerance());
        let range_from_domain = param_range.is_none();
        let trim_stated = !range_from_domain || trim_unbound;
        let curve_index = curve
            .as_ref()
            .and_then(|carrier| curve_indices.get(carrier).copied());
        let curve_is_unknown = curve_index.is_some_and(|index| {
            matches!(
                ir.geometry.curves[index].geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
            )
        });
        let mut resolved = None;
        let mut trim_failed = None;
        let mut domain_fallback = None;
        if curve.is_none() || curve_is_unknown {
            resolved = Some(classify_no_curve(param_range.is_some(), trim_node_stated));
        } else if let (Some(carrier), Some(range)) = (&curve, param_range.or(domain_range)) {
            let oriented = if let Some((curve_index, start, end)) = curve_index
                .zip(vertex_positions.get(&start).copied())
                .zip(vertex_positions.get(&end).copied())
                .map(|((curve_index, start), end)| (curve_index, start, end))
            {
                let edge_geometry_range = EdgeGeometryRange {
                    geometry: &ir.geometry.curves[curve_index].geometry,
                    curve: carrier,
                    range,
                    ends: EdgeEnds {
                        directed: sense.is_some(),
                        ..EdgeEnds::new(
                            [start, end],
                            edge_tolerance,
                            curve_cache_tolerances.get(carrier).copied(),
                            ir.tolerances.linear,
                        )
                    },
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
                        &procedural_curve_indices,
                        &surface_indices,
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
                    if let EdgeRangeReading::OffChart(gap) = reading {
                        let bound = gap * (1.0 + OFF_CHART_TOLERANCE_MARGIN);
                        if edge_tolerance.is_none_or(|stated| stated.get() < bound) {
                            edge_tolerance = cadmpeg_ir::scalar::PositiveLength::new(bound);
                            annotations.derived(&id, "tolerance")?;
                        }
                    }
                    match classify_oriented_range(oriented, reverse_edge, reading, trim_stated) {
                        OrientedRangeOutcome::Resolved(answer) => resolved = Some(answer),
                        OrientedRangeOutcome::PendingDomain {
                            trim_failed: trim,
                            domain_fallback: fallback,
                        } => {
                            trim_failed = trim;
                            domain_fallback = fallback;
                        }
                    }
                    if reverse_edge {
                        std::mem::swap(&mut start, &mut end);
                        against_source = !against_source;
                    }
                }
                None => {
                    trim_failed = trim_stated.then_some(TrimFailure::Missed);
                }
            }
        } else if trim_unbound {
            trim_failed = Some(TrimFailure::Unbound);
        }

        // A vertexless ring EDGE traverses the closed domain of its B-curve
        // once (`parasolid.md` §5.3).
        if resolved.is_none() && synthesized_start {
            let domain = curve_index
                .and_then(|index| ring_bcurve_domain(&ir.geometry.curves[index].geometry));
            if let Some(domain) = domain {
                resolved = Some(match trim_failed {
                    Some(trim) => EdgeRangeAnswer::Reanchored {
                        range: domain,
                        trim,
                        source: EdgeRangeSource::Domain,
                    },
                    None => EdgeRangeAnswer::Derived(domain),
                });
            }
        }
        let range_state = match resolved {
            Some(answer) => EdgeRangeState::Resolved(answer),
            None => {
                let mut nurbs_range_job = None;
                if let Some((curve_index, &start_vertex, &end_vertex)) = curve_index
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
                                ends: EdgeEnds::new(
                                    [start_vertex, end_vertex],
                                    edge_tolerance,
                                    curve.as_ref().and_then(|carrier| {
                                        curve_cache_tolerances.get(carrier).copied()
                                    }),
                                    ir.tolerances.linear,
                                ),
                            });
                            nurbs_range_job = Some(job_idx);
                        }
                    }
                }
                EdgeRangeState::Pending {
                    trim_failed,
                    domain_fallback,
                    nurbs_range_job,
                }
            }
        };
        prepared_edges.push(PreparedEdge {
            xmt: node.xmt(),
            id,
            curve,
            range_state,
            start,
            end,
            against_source,
            edge_tolerance,
            stated_tolerance: decoded_tolerance(fields.tolerance()),
        });
    }
    let nurbs_ranges = ctx.try_map_ordered_with(
        Schedule::at_once(completion_geometry_budget.workers()).when(range_jobs.len() >= 4),
        &range_jobs,
        |ctx, job| match ir.geometry.curves[job.curve_index].geometry.solved() {
            Some(SolvedCurveGeometry::Nurbs(nurbs)) => vertex_range_nurbs(ctx, nurbs, &job.ends),
            _ => Ok(Err(UnresolvedRangeReason::NoDomain)),
        },
    )?;
    for PreparedEdge {
        xmt,
        id,
        curve,
        range_state,
        mut start,
        mut end,
        mut against_source,
        mut edge_tolerance,
        stated_tolerance,
    } in prepared_edges
    {
        let answer = match range_state {
            EdgeRangeState::Resolved(answer) => answer,
            EdgeRangeState::Pending {
                trim_failed,
                domain_fallback,
                nurbs_range_job,
            } => {
                if let Some(job) = nurbs_range_job {
                    match nurbs_ranges[job] {
                        Ok((range, reverse_edge)) => {
                            if reverse_edge {
                                std::mem::swap(&mut start, &mut end);
                                against_source = !against_source;
                            }
                            match trim_failed {
                                Some(trim) => EdgeRangeAnswer::Reanchored {
                                    range,
                                    trim,
                                    source: EdgeRangeSource::Vertices,
                                },
                                None => EdgeRangeAnswer::Derived(range),
                            }
                        }
                        Err(reason) => match domain_fallback {
                            Some((trim, range)) => EdgeRangeAnswer::Reanchored {
                                range,
                                trim,
                                source: EdgeRangeSource::Domain,
                            },
                            None => match trim_failed {
                                Some(trim) => EdgeRangeAnswer::Absent(NoRangeReason::Trim {
                                    trim,
                                    fallback: Some(reason),
                                }),
                                None => EdgeRangeAnswer::Absent(NoRangeReason::Unresolved(reason)),
                            },
                        },
                    }
                } else {
                    let derived = vertex_range(
                        ir,
                        &curve_indices,
                        curve.as_ref(),
                        [
                            vertex_positions.get(&start).copied(),
                            vertex_positions.get(&end).copied(),
                        ],
                    );
                    if let Some((range, reverse_edge)) = derived {
                        if reverse_edge {
                            std::mem::swap(&mut start, &mut end);
                            against_source = !against_source;
                        }
                        match trim_failed {
                            Some(trim) => EdgeRangeAnswer::Reanchored {
                                range,
                                trim,
                                source: EdgeRangeSource::Vertices,
                            },
                            None => EdgeRangeAnswer::Derived(range),
                        }
                    } else if let Some((trim, range)) = domain_fallback {
                        EdgeRangeAnswer::Reanchored {
                            range,
                            trim,
                            source: EdgeRangeSource::Domain,
                        }
                    } else {
                        let solved = curve
                            .as_ref()
                            .and_then(|carrier| curve_indices.get(carrier).copied())
                            .and_then(|index| ir.geometry.curves[index].geometry.solved());
                        match (trim_failed, solved) {
                            (
                                Some(trim),
                                Some(
                                    SolvedCurveGeometry::Circle(_)
                                    | SolvedCurveGeometry::Ellipse(_),
                                ),
                            ) => EdgeRangeAnswer::Absent(NoRangeReason::Trim {
                                trim,
                                fallback: Some(UnresolvedRangeReason::ConicVerticesUnresolved),
                            }),
                            (Some(trim), _) => EdgeRangeAnswer::Absent(NoRangeReason::Trim {
                                trim,
                                fallback: None,
                            }),
                            (
                                None,
                                Some(
                                    SolvedCurveGeometry::Circle(_)
                                    | SolvedCurveGeometry::Ellipse(_),
                                ),
                            ) => EdgeRangeAnswer::Absent(NoRangeReason::Unresolved(
                                UnresolvedRangeReason::ConicVerticesUnresolved,
                            )),
                            (None, Some(SolvedCurveGeometry::Nurbs(nurbs))) if nurbs.periodic() => {
                                EdgeRangeAnswer::Absent(NoRangeReason::Unresolved(
                                    UnresolvedRangeReason::PeriodicUntrimmed,
                                ))
                            }
                            (None, _) => EdgeRangeAnswer::Absent(NoRangeReason::UnboundedCurve),
                        }
                    }
                }
            }
        };
        let param_range = answer.range();
        if answer.is_derived() {
            annotations.derived(&id, "carrier.param_range")?;
        }
        if let Some(loss) = answer.into_loss(stream_index, id.clone()) {
            edge_interval_losses.push(loss);
        }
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
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(start, end)),
            tolerance: edge_tolerance,
            ..Edge::new(
                id.clone(),
                cadmpeg_ir::topology::EdgeCarrier::new(curve, param_range)
                    .map_err(CodecError::malformed)?,
            )
        });
        edges.insert(xmt, id);
        if against_source {
            edges_against_source.insert(xmt);
        }
    }
    let edge_curves_by_id: Lookup<EdgeId, CurveId> = curves_of_edges(&ir.geometry.edges)
        .into_iter()
        .map(|(edge, curve)| (edge.clone(), curve.clone()))
        .collect();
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
    if faces.is_empty() {
        let stated = graph.stated_face_count();
        if stated > 0 {
            projection_issues.push(XtProjectIssue::FacesNotEmitted {
                stream: stream_index,
                faces: stated,
                refusal: graph.shell_refusal(),
            });
        }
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
        } else if !matches!(
            graph.decoded_fin_of(*xmt),
            Some(crate::xt::topology::DecodedFin::VertexLoop(_))
        ) {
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
                        .map(cadmpeg_ir::scalar::FiniteVector::get))
                    .or_else(|| pcurve_parameter_range(&carrier.geometry));
                Some((*fin_xmt, edge, support, carrier, parameter_range))
            })
            .collect();
        let checks = { check_fin_endpoints(&index, &tasks, fin_pcurve_check_budget) }?;
        let mut valid_pcurve_fins: Membership<u32> = Membership::default();
        for ((fin_xmt, edge, support, carrier, parameter_range), check) in
            tasks.into_iter().zip(checks)
        {
            let endpoints = match check {
                PcurveEndpointCheck::Matched(endpoints) => endpoints,
                PcurveEndpointCheck::Mismatched(ends)
                    if graph.closed_null_fin_edge(fin_xmt)
                        && pcurve_closes_on_ring(
                            fin_pcurve_check_budget.ctx,
                            &index,
                            edge,
                            carrier
                                .fit_tolerance()
                                .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
                            ends,
                        )? =>
                {
                    valid_pcurve_fins.insert(fin_xmt);
                    continue;
                }
                check => {
                    let missed = matches!(check, PcurveEndpointCheck::Mismatched(_));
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
        let stated_range = fields
            .curve_xmt
            .and_then(|target| trim_ranges.get(&u32::from(target)).copied());
        let pcurve_use_range = fields
            .curve_xmt
            .zip(stated_range)
            .and_then(|(target, range)| {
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
        let mut attached_pcurve_use_range = pcurve.as_ref().and_then(|pcurve_id| {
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
        if pcurve.is_some() && stated_range.is_some() && attached_pcurve_use_range.is_none() {
            dropped_pcurve_intervals += 1;
        }
        if stated_range.is_none() {
            attached_pcurve_use_range = pcurve
                .as_ref()
                .and_then(|pcurve| extended_pcurve_domains.get(pcurve).copied());
            if attached_pcurve_use_range.is_some() {
                annotations.derived(&id, "pcurves.0.parameter_range")?;
            }
        }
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
                                cadmpeg_ir::scalar::FiniteVector::new(range)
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
                    drops_interval: stated_range.is_some() && use_range.is_none(),
                    missed_before_completion: missed,
                    vertexless_ring: graph.closed_null_fin_edge(fin_xmt),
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
                parameter_range: attached_pcurve_use_range
                    .map(cadmpeg_ir::scalar::DirectedParameterRange::new)
                    .transpose()
                    .map_err(CodecError::malformed)?,
                ..cadmpeg_ir::topology::PcurveUse::new(pcurve)
            });
        }
        let sense = if fields
            .edge
            .is_some_and(|target| edges_against_source.contains(&u32::from(target)))
        {
            fields.sense.reversed()
        } else {
            fields.sense
        };
        ir.geometry.coedges.push(Coedge {
            pcurves: pcurve_uses,
            ..Coedge::new(id.clone(), loop_id.clone(), edge, radial_next, sense)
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
    let pending_surface_indices: Vec<Option<usize>> = pending_faces
        .iter()
        .map(|pending| surface_indices.get(&pending.surface).copied())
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
            tolerance: pending.tolerance,
            ..Face::new(
                pending.id,
                pending.shell,
                pending.surface,
                pending.sense,
                loops,
            )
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
        ir,
        &serialized_branch_pcurves,
        intersection_starts.coedges,
        intersection_starts.procedural_curves,
        annotations,
        completion_geometry_budget,
    )?;
    if host.derive_intersection_lanes {
        {
            complete_exact_boundary_intersection_pcurves_with_budget(
                ir,
                annotations,
                (procedural_start, completion_ledger),
                exact_transfer_budget,
                completion_geometry_budget,
            )
        }?;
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
        edge_interval_losses,
        ring_start_conflicts,
        dropped_pcurve_intervals,
        derived_body,
        chart_edges,
    })
}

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
        let loop_xmt = match graph.decoded_fin_of(fin.xmt()) {
            Some(crate::xt::topology::DecodedFin::Edge(fields)) => fields.loop_xmt,
            Some(crate::xt::topology::DecodedFin::VertexLoop(fields)) => fields.loop_xmt,
            None => None,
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
            let (needs, edges, vertex) = match graph.decoded_fin_of(fin.xmt()) {
                Some(crate::xt::topology::DecodedFin::Edge(fields)) => {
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
                Some(crate::xt::topology::DecodedFin::VertexLoop(fields)) => {
                    (loop_entry.clone(), Vec::new(), fields.vertex)
                }
                None => (loop_entry.clone(), Vec::new(), None),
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

fn vertex_point_key(vertex: &Node) -> Option<(NodeKind, u32)> {
    vertex
        .vertex_fields()
        .and_then(|fields| fields.point)
        .map(|target| (NodeKind::Point, u32::from(target)))
}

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
        ir.geometry
            .vertices
            .push(Vertex::new(vertex.clone(), point));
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

pub(crate) struct UnresolvedTopologyStream<'inputs> {
    pub(crate) stream_index: usize,
    pub(crate) graph: &'inputs Graph,
    pub(crate) surfaces: &'inputs mut BTreeMap<u32, SurfaceId>,
    pub(crate) curves: &'inputs mut BTreeMap<u32, CurveId>,
    pub(crate) pcurves: &'inputs BTreeMap<u32, PcurveId>,
    pub(crate) source_stream: &'inputs cadmpeg_ir::annotations::StreamHandle,
    pub(crate) host: &'inputs XtProjectionHost<'inputs>,
}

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

        ir.geometry.surfaces.push(Surface::new(
            id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                record: Some(unknown.clone()),
            }),
        ));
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

        ir.geometry.curves.push(Curve::new(
            id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                record: Some(unknown.clone()),
            }),
        ));
        curves.insert(curve_xmt, id);
    }
    Ok(())
}

/// The first `FIN.curve` that `resolves` accepts among the FINs of an edge, in
/// radial order from `first_fin`, and the FIN that names it, which comes first.
fn edge_fin_curve(
    graph: &Graph,
    first_fin: u32,
    resolves: impl Fn(u32) -> bool,
) -> Option<(u32, u32)> {
    let mut visited = BTreeSet::new();
    let mut current = first_fin;
    while visited.insert(current) {
        let fields = graph.fin_fields_of(current)?;
        if let Some(xmt) = fields
            .curve_xmt
            .map(u32::from)
            .filter(|xmt| *xmt > 1 && resolves(*xmt))
        {
            return Some((current, xmt));
        }
        current = u32::from(fields.other?);
    }
    None
}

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

pub(crate) fn curve_tag(
    annotation: &dyn super::identity::XtAnnotationProfile,
    geometry: &SolvedCurveGeometry,
) -> &'static str {
    match geometry.unplaced() {
        SolvedCurveGeometry::Line(_) => annotation.label(XtAnnotationSite::Line),
        SolvedCurveGeometry::Circle(_) => annotation.label(XtAnnotationSite::Circle),
        SolvedCurveGeometry::Ellipse(_) => annotation.label(XtAnnotationSite::Ellipse),
        SolvedCurveGeometry::Parabola(_) => annotation.label(XtAnnotationSite::Parabola),
        SolvedCurveGeometry::Hyperbola(_) => annotation.label(XtAnnotationSite::Hyperbola),
        SolvedCurveGeometry::Degenerate(_) => annotation.label(XtAnnotationSite::DegenerateCurve),
        SolvedCurveGeometry::Nurbs(_) => annotation.label(XtAnnotationSite::NurbsCurve),
        SolvedCurveGeometry::Composite { .. } => annotation.label(XtAnnotationSite::CompositeCurve),
        SolvedCurveGeometry::Polyline(_) => annotation.label(XtAnnotationSite::Polyline),
        SolvedCurveGeometry::Transformed(_) | SolvedCurveGeometry::Unknown { .. } => {
            annotation.label(XtAnnotationSite::UnknownCurve)
        }
    }
}

/// Admit a metre tolerance in millimetres. The scaled value is finite and
/// positive exactly when the metre value is and scaling does not overflow,
/// and the negative missing-tolerance sentinel is refused by its sign.
pub(crate) fn decoded_tolerance(value: f64) -> Option<cadmpeg_ir::scalar::PositiveLength> {
    cadmpeg_ir::scalar::PositiveLength::new(value * MM_PER_METRE)
}

pub(crate) struct ClosedEdge<'inputs> {
    pub(crate) scope: &'inputs XtIdScope,
    pub(crate) profiles: XtProfiles<'inputs>,
    pub(crate) projection: &'inputs dyn EmittedProjectionHost,
    pub(crate) edge: (u32, usize),
    pub(crate) position: FinitePoint3,
    pub(crate) source_stream: &'inputs cadmpeg_ir::annotations::StreamHandle,
    pub(crate) tolerance: Option<cadmpeg_ir::scalar::PositiveLength>,
}

// resource-cap: MAX_CLOSED_EDGE_VERTEX_WORK = 4
const MAX_CLOSED_EDGE_VERTEX_WORK: usize = 1 << 24;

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
    let once = traverses_closed_curve_once(solved, range)?;
    (!once).then_some("has a range that does not traverse its closed curve once")
}

/// Whether `range` runs over the closed curve `solved` exactly once. `None` for
/// a curve that is not closed.
pub fn traverses_closed_curve_once(solved: &SolvedCurveGeometry, range: [f64; 2]) -> Option<bool> {
    let domain = solved.closed_traversal_range()?.endpoints();
    let [low, high] = [range[0].min(range[1]), range[0].max(range[1])];
    Some(match solved {
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => {
            high > low && (high - low - (domain[1] - domain[0])).abs() <= EPS_CONIC_FULL_TURN_SWEEP
        }
        _ => [low, high] == domain,
    })
}

pub(crate) fn ring_bcurve_domain(geometry: &CurveGeometry) -> Option<[f64; 2]> {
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

pub(crate) fn closed_edge_curve_point(
    curve: &CurveId,
    geometry: &CurveGeometry,
    range: Option<[f64; 2]>,
    curve_point_cache: &mut CurvePointCache,
    ctx: &DecodeContext<'_>,
) -> Result<Option<FinitePoint3>, CodecError> {
    let parameter = range.map_or_else(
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
    let vertex_budget = GeometryWorkBudget::from_context(ctx, MAX_CLOSED_EDGE_VERTEX_WORK);
    curve_point_cache.point_with_budget(curve, geometry, parameter, &vertex_budget)
}

pub(crate) fn synthesize_closed_edge_vertex(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    closed_edge: &ClosedEdge<'_>,
) -> Result<VertexId, CodecError> {
    let &ClosedEdge {
        scope,
        profiles,
        projection,
        edge: (edge_xmt, offset),
        position,
        source_stream,
        tolerance,
    } = closed_edge;
    let offset = cadmpeg_core::decode::u64_from_index(offset);
    let point: PointId = scope.id_from_display_kind(
        profiles.identity.kind(XtIdentityKind::ClosedEdgePoint),
        format_args!("closed-edge-{edge_xmt}"),
    )?;
    let vertex: VertexId = scope.id_from_display_kind(
        profiles.identity.kind(XtIdentityKind::ClosedEdgeVertex),
        format_args!("closed-edge-{edge_xmt}"),
    )?;
    annotations.note(
        &point,
        source_stream,
        offset,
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
        offset,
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
        tolerance,
        ..Vertex::new(vertex.clone(), point)
    });
    Ok(vertex)
}

fn vertex_range_nurbs(
    ctx: &DecodeContext<'_>,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    ends: &EdgeEnds,
) -> Result<Result<([f64; 2], bool), UnresolvedRangeReason>, CodecError> {
    use super::emitted::project::{
        nurbs_parameter_at_point, nurbs_vertex_range, InverseResolution,
    };
    if nurbs.periodic() {
        return Ok(Err(UnresolvedRangeReason::PeriodicUntrimmed));
    }
    let [start, end] = ends.positions;
    if let (InverseResolution::Unique(first), InverseResolution::Unique(last)) = (
        nurbs_parameter_at_point(ctx, nurbs, start)?,
        nurbs_parameter_at_point(ctx, nurbs, end)?,
    ) {
        return Ok(match first.partial_cmp(&last) {
            Some(std::cmp::Ordering::Less) => Ok(([first, last], false)),
            Some(std::cmp::Ordering::Greater) => Ok(([last, first], true)),
            _ => Err(UnresolvedRangeReason::EqualParameters),
        });
    }
    nurbs_vertex_range(ctx, nurbs, ends.positions, ends.allowance(ends.positions))
}

/// The range that the vertices give an edge on a circle or an ellipse.
fn vertex_range(
    ir: &CadIr,
    curve_indices: &Lookup<CurveId, usize>,
    curve: Option<&CurveId>,
    [start, end]: [Option<(Point3, Option<f64>)>; 2],
) -> Option<([f64; 2], bool)> {
    use super::emitted::project::{conic_edge_range, looser_tolerance};
    let geometry = &ir
        .geometry
        .curves
        .get(*curve_indices.get(curve?)?)?
        .geometry;
    let ((start, start_tolerance), (end, end_tolerance)) = (start?, end?);
    let allowance = |tolerance: Option<f64>| {
        tolerance.map_or(LINEAR_RESOLUTION_MM, |tolerance| {
            looser_tolerance(tolerance, LINEAR_RESOLUTION_MM)
        })
    };
    let closed = start.distance(end) <= LINEAR_RESOLUTION_MM;
    conic_edge_range(
        geometry,
        false,
        [start, end],
        [allowance(start_tolerance), allowance(end_tolerance)],
        closed,
    )
    .map(|(range, _)| (range, false))
}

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
    lifted_curve_point(index, surface, &pcurve.geometry, start, vertex_budget)
}

/// The two points of a `TRIMMED_CURVE` that bounds a ring edge. They are one
/// point, where the ring starts (`parasolid.md` §6.4).
#[derive(Clone, Copy)]
struct RingTrimPoints {
    /// The points at the lower and at the higher parameter.
    points: [FinitePoint3; 2],
    /// The tolerance to the original curve of the `SP_CURVE` below the trim,
    /// where that curve carries the edge. The points are on the surface.
    original_miss: Option<cadmpeg_ir::scalar::PositiveLength>,
}

impl RingTrimPoints {
    /// `None` where the record states a null point.
    fn new(
        trim: &TrimmedCurve,
        original_miss: Option<cadmpeg_ir::scalar::PositiveLength>,
    ) -> Option<Self> {
        let mut points = trim.state.points();
        let [first, last] = trim.state.parameters();
        if first > last {
            points.reverse();
        }
        let null = crate::records::fields::NULL_REAL * MM_PER_METRE;
        if points.as_flattened().contains(&null) {
            return None;
        }
        let [Some(low), Some(high)] = points.map(|point| FinitePoint3::new(Point3::from(point)))
        else {
            return None;
        };
        Some(Self {
            points: [low, high],
            original_miss,
        })
    }

    /// The one point that both are within `allowed`.
    fn closed(self, allowed: f64) -> Option<FinitePoint3> {
        let [low, high] = self.points;
        (low.get().distance(high.get()) <= allowed).then_some(low)
    }

    /// The largest distance of `point` from the two points, or between them.
    fn gap(self, point: FinitePoint3) -> f64 {
        let [low, high] = self.points.map(FinitePoint3::get);
        let point = point.get();
        low.distance(high)
            .max(point.distance(low))
            .max(point.distance(high))
    }
}

fn lifted_curve_point(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    pcurve: &PcurveGeometry,
    parameter: f64,
    vertex_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<FinitePoint3>, CodecError> {
    let admission = cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(vertex_budget.ctx);
    let Some(uv) = finite_or_refusal(admission.within_work_slice(vertex_budget, |admission| {
        cadmpeg_ir::eval::decode::pcurve_uv(admission, pcurve, parameter)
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

pub(crate) fn canonical_trim_range(geometry: &CurveGeometry, raw: [f64; 2]) -> Option<[f64; 2]> {
    match geometry {
        CurveGeometry::Solved(solved) => canonical_trim_range_solved(solved, raw),
        CurveGeometry::Procedural { .. } => Some(raw),
    }
}

fn canonical_trim_range_solved(solved: &SolvedCurveGeometry, raw: [f64; 2]) -> Option<[f64; 2]> {
    match solved {
        SolvedCurveGeometry::Line(_) => {
            let range = [raw[0] * MM_PER_METRE, raw[1] * MM_PER_METRE];
            range.into_iter().all(f64::is_finite).then_some(range)
        }
        SolvedCurveGeometry::Nurbs(nurbs) => clamped_to_domain(
            cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)?,
            raw,
        ),
        _ => Some(raw),
    }
}

pub(crate) fn bound_trim_range_solved(
    solved: &SolvedCurveGeometry,
    raw: [f64; 2],
) -> Option<[f64; 2]> {
    let SolvedCurveGeometry::Nurbs(nurbs) = solved else {
        return canonical_trim_range_solved(solved, raw);
    };
    if nurbs.periodic() {
        return canonical_trim_range_solved(solved, raw);
    }
    let domain = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)?.endpoints();
    let range = raw.map(|value| value.clamp(domain[0], domain[1]));
    (raw.into_iter().all(f64::is_finite) && (range[0] != range[1] || raw[0] == raw[1]))
        .then_some(range)
}

pub(crate) fn bound_trim_range(geometry: &CurveGeometry, raw: [f64; 2]) -> Option<[f64; 2]> {
    let CurveGeometry::Solved(solved) = geometry else {
        return canonical_trim_range(geometry, raw);
    };
    bound_trim_range_solved(solved, raw)
}

pub(crate) fn canonical_pcurve_trim_range(geometry: &PcurveGeometry, raw: [f64; 2]) -> [f64; 2] {
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return raw;
    };
    nurbs_pcurve_parameter_domain(nurbs.degree(), nurbs.knots(), nurbs.pole_rows().count())
        .and_then(|domain| clamped_to_domain(domain, raw))
        .unwrap_or(raw)
}

fn clamped_to_domain(domain: IncreasingParameterInterval, raw: [f64; 2]) -> Option<[f64; 2]> {
    let [first, last] = domain.endpoints();
    let epsilon = EPS_EMIT_CANONICAL_TRIM_RANGE_E6 * (1.0 + first.abs().max(last.abs()));
    range_within_domain(raw, domain, epsilon)
}

fn range_within_domain(
    range: [f64; 2],
    domain: IncreasingParameterInterval,
    allowance: f64,
) -> Option<[f64; 2]> {
    let end = |parameter| within_domain(parameter, domain, allowance);
    Some([end(range[0])?, end(range[1])?])
}

// resource-cap: MAX_CURVE_POINT_CACHE_ENTRIES = N
const MAX_CURVE_POINT_CACHE_ENTRIES: usize = 131_072;

#[derive(Default)]
pub(crate) struct CurvePointCache {
    entries: BTreeMap<CurveId, BTreeMap<u64, Option<FinitePoint3>>>,
    len: usize,
}

impl CurvePointCache {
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
pub(crate) fn curve_sense(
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

/// The start and end of an EDGE along its curve. FIN.vertex closes its FIN
/// (`parasolid.md` §5.3), so the FIN of sense `fin` ends at `at_fin` and
/// begins at `at_opening`, the vertex of its partner. An
/// EDGE without a curve sense runs with its FIN's sense alone.
pub fn ends_along_curve<T>(
    fin: cadmpeg_ir::topology::Sense,
    curve: Option<cadmpeg_ir::topology::Sense>,
    at_fin: T,
    at_opening: T,
) -> [T; 2] {
    use cadmpeg_ir::topology::Sense;
    if (fin == Sense::Forward) == (curve != Some(Sense::Reversed)) {
        [at_opening, at_fin]
    } else {
        [at_fin, at_opening]
    }
}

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
    let [along, against] = sphere_poles(sphere);
    Some(if latitude > 0.0 { along } else { against })
}

pub(crate) fn face_sense(graph: &Graph, fields: &FaceFields) -> cadmpeg_ir::topology::Sense {
    let reverse = fields
        .surface
        .is_some_and(|target| model_normal_reversed(graph, u32::from(target)));
    if reverse {
        fields.sense.reversed()
    } else {
        fields.sense
    }
}

fn model_normal_reversed(graph: &Graph, xmt: u32) -> bool {
    [
        NodeKind::Plane,
        NodeKind::Cylinder,
        NodeKind::Cone,
        NodeKind::Sphere,
        NodeKind::Torus,
        NodeKind::SweptSurface,
        NodeKind::SpunSurface,
        NodeKind::OffsetSurface,
    ]
    .into_iter()
    .find_map(|kind| Some((kind, graph.get(kind, xmt)?)))
    .and_then(|(kind, node)| {
        crate::geometry::model_normal_reversed(
            u16::from(kind.code()),
            node.common_header()
                .is_some_and(|(sense, _)| sense == cadmpeg_ir::topology::Sense::Reversed),
            || crate::xt::carrier::offset::spun_offset_lineage(graph, node),
        )
    })
    .unwrap_or(false)
}

/// Move the trim of each ring EDGE that lies whole widths of the knot domain
/// outside its parameter-space curve into the domain, where the curve then runs
/// between the two points of the `TRIMMED_CURVE` (`parasolid.md` §6.4). Any
/// other trim keeps its interval: the parameters of the FINs beside it follow
/// on from there.
pub(crate) fn move_trims_into_pcurve_domains(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    view: &super::graph::StreamView<'_>,
    pcurves: &BTreeMap<u32, PcurveId>,
    supports: &BTreeMap<u32, SurfaceId>,
    trim_ranges: &mut BTreeMap<u32, [f64; 2]>,
) -> Result<(), CodecError> {
    let index = std::cell::OnceCell::new();
    let ring_curves = std::cell::OnceCell::new();
    for trim in &view.trimmed_curves {
        let (Some(pcurve), Some(support), Some(range)) = (
            pcurves.get(&trim.xmt),
            supports.get(&trim.xmt),
            trim_ranges.get_mut(&trim.xmt),
        ) else {
            continue;
        };
        let index = index.get_or_init(|| cadmpeg_ir::index::ModelIndex::new_model_only(ir));
        let Some(geometry) = index
            .pcurves(pcurve.as_str(), cadmpeg_ir::index::StandardIndex)
            .map(|pcurve| &pcurve.geometry)
        else {
            continue;
        };
        let Some(moved) = range_moved_into_domain(geometry, *range) else {
            continue;
        };
        if !ring_curves
            .get_or_init(|| curves_of_rings_alone(&view.graph))
            .contains(&trim.xmt)
        {
            continue;
        }
        let budget = GeometryWorkBudget::from_context(ctx, MAX_CLOSED_EDGE_VERTEX_WORK);
        let mut stated = true;
        for (parameter, point) in moved.into_iter().zip(trim.state.points()) {
            let on_curve = lifted_curve_point(index, support, geometry, parameter, &budget)?;
            stated &= on_curve.is_some_and(|on_curve| {
                on_curve.get().distance(Point3::from(point)) <= LINEAR_RESOLUTION_MM
            });
        }
        if stated {
            *range = moved;
        }
    }
    Ok(())
}

/// The curves that FINs name, where each of those FINs is on a ring EDGE.
fn curves_of_rings_alone(graph: &Graph) -> BTreeSet<u32> {
    let mut rings = BTreeSet::new();
    let mut others = BTreeSet::new();
    for fin in graph.of_kind(NodeKind::Fin) {
        let Some(fields) = graph.fin_fields_of(fin.xmt()) else {
            continue;
        };
        let edge = fields
            .edge
            .and_then(|edge| graph.get(NodeKind::Edge, u32::from(edge)))
            .and_then(|edge| edge.edge_fields()?.curve);
        let on = if graph.closed_null_fin_edge(fin.xmt()) {
            &mut rings
        } else {
            &mut others
        };
        on.extend(
            [fields.curve_xmt, edge]
                .into_iter()
                .flatten()
                .map(u32::from),
        );
    }
    rings.retain(|curve| !others.contains(curve));
    rings
}

/// `range` moved by whole widths of the knot domain of a curve that is not
/// periodic. `None` where the range is in the domain or no move puts it there.
fn range_moved_into_domain(geometry: &PcurveGeometry, range: [f64; 2]) -> Option<[f64; 2]> {
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return None;
    };
    if nurbs.periodic() || snap_pcurve_use_range(geometry, range).is_some() {
        return None;
    }
    let [lower, upper] = pcurve_parameter_range(geometry)?;
    let width = upper - lower;
    let widths = ((range[0].midpoint(range[1]) - lower) / width).floor();
    snap_pcurve_use_range(geometry, range.map(|value| value - widths * width))
}

// resource-cap: MAX_CLOSED_PCURVE_SEAM_COPIES = 2
const MAX_CLOSED_PCURVE_SEAM_COPIES: usize = 2;
const CLOSED_PCURVE_SEAM_PERIOD_TOL: f64 = 1.0e-9;
const CLOSED_PCURVE_SEAM_NONPERIODIC_TOL: f64 = 1.0e-9;
const CLOSED_PCURVE_SEAM_WEIGHT_REL_TOL: f64 = 1.0e-12;

fn closed_pcurve_seam_shift(
    first: Point2,
    last: Point2,
    periods: [Option<f64>; 2],
) -> Option<[f64; 2]> {
    let deltas = [last.u - first.u, last.v - first.v];
    for (delta, period) in deltas.into_iter().zip(periods) {
        if !delta.is_finite() {
            return None;
        }
        match period {
            Some(period) if period.is_finite() && period > 0.0 => {
                let turns = (delta / period).round();
                if (delta - turns * period).abs() > period * CLOSED_PCURVE_SEAM_PERIOD_TOL {
                    return None;
                }
            }
            _ => {
                if delta.abs() > CLOSED_PCURVE_SEAM_NONPERIODIC_TOL {
                    return None;
                }
            }
        }
    }
    Some(deltas)
}

fn clamped_pcurve_domain(
    nurbs: &cadmpeg_ir::geometry::pcurve::PcurveNurbs,
) -> Option<(usize, [f64; 2])> {
    if nurbs.periodic() || nurbs.degree() == 0 {
        return None;
    }
    let degree = usize::try_from(nurbs.degree()).ok()?;
    let count = nurbs.pole_rows().count();
    let knots = nurbs.knots().as_slice();
    if count <= degree || knots.len() != count + degree + 1 {
        return None;
    }
    let lower = knots[0];
    let upper = knots[knots.len() - 1];
    if !lower.is_finite() || !upper.is_finite() || upper <= lower {
        return None;
    }
    let clamped = knots[..=degree].iter().all(|&knot| knot == lower)
        && knots[count..].iter().all(|&knot| knot == upper);
    clamped.then_some((degree, [lower, upper]))
}

/// The pcurves an extension changed, and the stored domain of each that a use
/// without a trim interval reads.
type ExtendedPcurves = (Vec<PcurveId>, BTreeMap<PcurveId, [f64; 2]>);

/// Extend a clamped, non-periodic `SP_CURVE` pcurve whose ends close on its
/// support surface (modulo the support's parameter periods) by concatenating
/// exact C0 shifted copies across the seam when a `TRIMMED_CURVE` interval
/// crosses the knot domain boundary.
pub(crate) fn extend_closed_pcurve_domains(
    ir: &mut CadIr,
    pcurves: &BTreeMap<u32, PcurveId>,
    supports: &BTreeMap<u32, SurfaceId>,
    trim_ranges: &BTreeMap<u32, [f64; 2]>,
) -> ExtendedPcurves {
    let mut positions: Option<HashMap<&str, usize>> = None;
    let mut hulls: BTreeMap<&PcurveId, (usize, SurfaceId, [f64; 2])> = BTreeMap::new();
    let mut untrimmed: BTreeSet<&PcurveId> = BTreeSet::new();
    for (xmt, pcurve_id) in pcurves {
        let Some(range) = trim_ranges.get(xmt) else {
            untrimmed.insert(pcurve_id);
            continue;
        };
        let Some(support) = supports.get(xmt) else {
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
        if snap_pcurve_use_range(&pcurve.geometry, *range).is_some() {
            continue;
        }
        let Some([lower, upper]) = ordered_parameter_range(*range) else {
            continue;
        };
        let (_, _, hull) = hulls
            .entry(pcurve_id)
            .or_insert_with(|| (position, support.clone(), [lower, upper]));
        hull[0] = hull[0].min(lower);
        hull[1] = hull[1].max(upper);
    }
    if hulls.is_empty() {
        return (Vec::new(), BTreeMap::new());
    }
    let periods_by_id: BTreeMap<PcurveId, [Option<f64>; 2]> = {
        let model_index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        hulls
            .iter()
            .map(|(&pcurve_id, (_, support, _))| {
                (
                    pcurve_id.clone(),
                    cadmpeg_ir::eval::swept::model_surface_periods(&model_index, support),
                )
            })
            .collect()
    };
    let hulls: Vec<(PcurveId, usize, [f64; 2])> = hulls
        .into_iter()
        .map(|(id, (position, _, hull))| (id.clone(), position, hull))
        .collect();
    let mut extended = Vec::new();
    let mut original_domains = BTreeMap::new();
    for (pcurve_id, position, [trim_low, trim_high]) in hulls {
        let Some(pcurve) = ir.geometry.pcurves.get_mut(position) else {
            continue;
        };
        let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
            continue;
        };
        let Some((degree, [lower, upper])) = clamped_pcurve_domain(nurbs) else {
            continue;
        };
        let width = upper - lower;
        let tolerance = pcurve_domain_allowance(lower, upper);
        let mut prepend = 0_usize;
        while prepend < MAX_CLOSED_PCURVE_SEAM_COPIES {
            let covered = cadmpeg_core::convert::f64_from_index(prepend).unwrap_or(0.0) * width;
            if trim_low < lower - tolerance - covered {
                prepend += 1;
            } else {
                break;
            }
        }
        let mut append = 0_usize;
        while append < MAX_CLOSED_PCURVE_SEAM_COPIES {
            let covered = cadmpeg_core::convert::f64_from_index(append).unwrap_or(0.0) * width;
            if trim_high > upper + tolerance + covered {
                append += 1;
            } else {
                break;
            }
        }
        let still_short = {
            let low_bound = lower
                - tolerance
                - cadmpeg_core::convert::f64_from_index(prepend).unwrap_or(0.0) * width;
            let high_bound = upper
                + tolerance
                + cadmpeg_core::convert::f64_from_index(append).unwrap_or(0.0) * width;
            trim_low < low_bound || trim_high > high_bound
        };
        if (prepend == 0 && append == 0) || still_short {
            continue;
        }
        let base_points: Vec<Point2> = nurbs
            .control_points()
            .into_iter()
            .map(cadmpeg_ir::scalar::FinitePoint2::get)
            .collect();
        let (Some(&first), Some(&last)) = (base_points.first(), base_points.last()) else {
            continue;
        };
        let periods = periods_by_id
            .get(&pcurve_id)
            .copied()
            .unwrap_or([None, None]);
        let Some([shift_u, shift_v]) = closed_pcurve_seam_shift(first, last, periods) else {
            continue;
        };
        let base_weights: Option<Vec<f64>> = nurbs
            .weights()
            .map(|weights| weights.iter().map(|weight| weight.get()).collect());
        if let Some(weights) = &base_weights {
            let (Some(&w_first), Some(&w_last)) = (weights.first(), weights.last()) else {
                continue;
            };
            let w_scale = w_first.abs().max(w_last.abs()).max(1.0);
            if (w_first - w_last).abs() > CLOSED_PCURVE_SEAM_WEIGHT_REL_TOL * w_scale {
                continue;
            }
        }
        let base_knots = nurbs.knots().as_slice();
        let start_copy = -isize::try_from(prepend).unwrap_or(0);
        let end_copy = isize::try_from(append).unwrap_or(0);
        let start_k = cadmpeg_core::convert::f64_from_index(prepend).unwrap_or(0.0);
        let mut new_knots: Vec<f64> = base_knots
            .iter()
            .map(|&knot| knot - start_k * width)
            .collect();
        let mut new_points: Vec<Point2> = base_points
            .iter()
            .map(|point| Point2 {
                u: point.u - start_k * shift_u,
                v: point.v - start_k * shift_v,
            })
            .collect();
        let mut new_weights = base_weights.clone();
        for copy in (start_copy + 1)..=end_copy {
            let k = if copy >= 0 {
                cadmpeg_core::convert::f64_from_index(copy.unsigned_abs()).unwrap_or(0.0)
            } else {
                -cadmpeg_core::convert::f64_from_index(copy.unsigned_abs()).unwrap_or(0.0)
            };
            new_knots.pop();
            new_knots.extend(
                base_knots[degree + 1..]
                    .iter()
                    .map(|&knot| knot + k * width),
            );
            new_points.extend(base_points[1..].iter().map(|point| Point2 {
                u: point.u + k * shift_u,
                v: point.v + k * shift_v,
            }));
            if let (Some(target), Some(source)) = (&mut new_weights, &base_weights) {
                target.extend_from_slice(&source[1..]);
            }
        }
        if new_points
            .iter()
            .any(|point| !point.u.is_finite() || !point.v.is_finite())
            || new_knots.iter().any(|knot| !knot.is_finite())
        {
            continue;
        }
        let Ok(extended_nurbs) = cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            nurbs.degree(),
            new_knots,
            new_points,
            new_weights,
            false,
        ) else {
            continue;
        };
        if untrimmed.contains(&pcurve_id) {
            original_domains.insert(pcurve_id.clone(), [lower, upper]);
        }
        pcurve.geometry = PcurveGeometry::Nurbs {
            nurbs: extended_nurbs,
        };
        extended.push(pcurve_id);
    }
    (extended, original_domains)
}

pub(crate) fn extend_linear_pcurve_domains(
    ir: &mut CadIr,
    pcurves: &BTreeMap<u32, PcurveId>,
    trim_ranges: &BTreeMap<u32, [f64; 2]>,
) -> Result<ExtendedPcurves, CodecError> {
    let mut positions: Option<HashMap<&str, usize>> = None;
    let mut hulls: BTreeMap<&PcurveId, (usize, [f64; 2])> = BTreeMap::new();
    let mut untrimmed: BTreeSet<&PcurveId> = BTreeSet::new();
    for (xmt, pcurve_id) in pcurves {
        let Some(range) = trim_ranges.get(xmt) else {
            untrimmed.insert(pcurve_id);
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
    let hulls: Vec<(PcurveId, usize, [f64; 2])> = hulls
        .into_iter()
        .map(|(id, (position, hull))| (id.clone(), position, hull))
        .collect();
    let mut extended = Vec::new();
    let mut original_domains = BTreeMap::new();
    for (pcurve_id, position, [lower, upper]) in hulls {
        let Some(pcurve) = ir.geometry.pcurves.get_mut(position) else {
            continue;
        };
        let Some((mut knots, mut points)) = linear_pcurve_points(&pcurve.geometry) else {
            continue;
        };
        let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
            continue;
        };
        if untrimmed.contains(&pcurve_id) {
            original_domains.insert(pcurve_id.clone(), [first, last]);
        }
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
        extended.push(pcurve_id);
    }
    Ok((extended, original_domains))
}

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
        .map(cadmpeg_ir::scalar::FinitePoint2::get)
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

fn linear_pcurve_point(span: &[f64], poles: &[Point2], parameter: f64) -> Point2 {
    let ratio = (parameter - span[0]) / (span[1] - span[0]);
    Point2 {
        u: poles[0].u + ratio * (poles[1].u - poles[0].u),
        v: poles[0].v + ratio * (poles[1].v - poles[0].v),
    }
}

/// The coedge use interval of a FIN whose curve is a `TRIMMED_CURVE`: the FIN
/// runs from `parm_1` to `parm_2` (`parasolid.md` §6.4).
pub fn fin_trim_use_range(range: [f64; 2]) -> Option<[f64; 2]> {
    (range.iter().all(|value| value.is_finite()) && range[0] != range[1]).then_some(range)
}

fn pcurve_domain_allowance(lower: f64, upper: f64) -> f64 {
    EPS_EMIT_CANONICAL_TRIM_RANGE_E6 * (upper - lower).abs().max(1.0)
}

/// Snap a pcurve trim range onto the pcurve's knot domain, admitting modeler
/// floating-point noise of `1e-6 * max(|domain width|, 1.0)`.
///
/// A periodic pcurve keeps a range no wider than one period plus the same
/// allowance, which may cross the seam. Returns `None` when an endpoint leaves
/// the domain by more than the allowance.
pub fn snap_pcurve_use_range(geometry: &PcurveGeometry, range: [f64; 2]) -> Option<[f64; 2]> {
    if let PcurveGeometry::Nurbs { nurbs } = geometry {
        if nurbs.periodic() {
            let [lower, upper] = cadmpeg_ir::geometry::nurbs::nurbs_pcurve_parameter_domain(
                nurbs.degree(),
                nurbs.knots().as_slice(),
                nurbs.pole_rows().count(),
            )?
            .endpoints();
            let period = upper - lower;
            let tolerance = pcurve_domain_allowance(lower, upper);
            return ((range[1] - range[0]).abs() <= period + tolerance).then_some(range);
        }
    }
    let Some([lower, upper]) = pcurve_parameter_range(geometry) else {
        return Some(range);
    };
    let tolerance = pcurve_domain_allowance(lower, upper);
    range_within_domain(
        range,
        IncreasingParameterInterval::new([lower, upper])?,
        tolerance,
    )
}

struct EdgeGeometryRange<'inputs> {
    geometry: &'inputs CurveGeometry,
    curve: &'inputs CurveId,
    range: [f64; 2],
    ends: EdgeEnds,
    procedural_curve: bool,
}

/// The vertices of an edge, and the tolerances that bound how far from them the
/// ends of its curve range can lie.
#[derive(Clone, Copy)]
pub(crate) struct EdgeEnds {
    pub(crate) positions: [Point3; 2],
    /// Those of the edge and of its two vertices.
    tolerances: [Option<f64>; 3],
    /// The tolerance of a curve that is a cache.
    fit: Option<f64>,
    linear: cadmpeg_ir::scalar::PositiveLength,
    /// Whether the file states how the edge runs along its curve.
    directed: bool,
}

impl EdgeEnds {
    pub(crate) fn new(
        [(start, start_tolerance), (end, end_tolerance)]: [(Point3, Option<f64>); 2],
        edge: Option<cadmpeg_ir::scalar::PositiveLength>,
        fit: Option<f64>,
        linear: cadmpeg_ir::scalar::PositiveLength,
    ) -> Self {
        Self {
            positions: [start, end],
            tolerances: [
                edge.map(cadmpeg_ir::scalar::PositiveLength::get),
                start_tolerance,
                end_tolerance,
            ],
            fit,
            linear,
            directed: true,
        }
    }

    /// The distance within which a position on the curve is on a vertex, by
    /// the rule that the validation of the edge applies. `at` are the positions
    /// on the curve, or the vertices where only their feet are sought.
    fn allowance(&self, [first, second]: [Point3; 2]) -> f64 {
        let [start, end] = self.positions;
        curve_end_allowance(
            self.linear,
            &self.tolerances,
            self.fit,
            &[start, end, first, second],
        )
    }

    /// `range` where the curve points `at` its ends lie on the vertices, and
    /// whether it runs from the end vertex to the start vertex. Where both
    /// directions fit, a direction that the file states stands, and the closer
    /// one holds otherwise.
    pub(crate) fn orient(&self, range: [f64; 2], at: [Point3; 2]) -> Option<([f64; 2], bool)> {
        let misses = EndMisses::new(at, self.positions);
        let sense = match misses.within(self.allowance(at))? {
            EndOrder::Either if !self.directed => misses.nearer(),
            order => order.sense(),
        };
        Some((range, sense == Some(cadmpeg_ir::topology::Sense::Reversed)))
    }
}

/// The curve points at the ends of `range`, or `None` where the curve has no
/// point at one of them.
pub(crate) fn range_points<E>(
    range: [f64; 2],
    mut point: impl FnMut(f64) -> Result<Option<FinitePoint3>, E>,
) -> Result<Option<[Point3; 2]>, E> {
    let [first, second] = [point(range[0])?, point(range[1])?];
    Ok(first
        .zip(second)
        .map(|(first, second)| [first.get(), second.get()]))
}

/// The angle in radians by which a stated circle or ellipse sweep can exceed
/// a full turn through the rounding of its ends.
const EPS_CONIC_FULL_TURN_SWEEP: f64 = 1.0e-9;

fn orient_edge_range_for_geometry_with_budget(
    edge_geometry_range: &EdgeGeometryRange<'_>,
    curve_point_cache: &mut CurvePointCache,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<([f64; 2], bool)>, CodecError> {
    let &EdgeGeometryRange {
        geometry,
        curve,
        range,
        ends,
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
            let turn = IncreasingParameterInterval::TURN;
            match canonical_periodic_range(range, turn, seam_allowance(turn)) {
                Some(range) => range,
                None => return Ok(None),
            }
        }
        _ => range,
    };
    let at = range_points(range, |parameter| {
        curve_point_cache.point_with_budget(curve, geometry, parameter, geometry_budget)
    })?;
    Ok(match at {
        Some(at) => ends.orient(range, at),
        None => procedural_curve.then_some((range, stated_against_curve)),
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum EdgeRangeReading {
    Stated,
    Domain,
    Vertices,
    OffChart(f64),
}

type ReadEdgeRange = (([f64; 2], bool), EdgeRangeReading);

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
    Ok(
        polyline_vertex_range(edge_geometry_range.geometry, &edge_geometry_range.ends)
            .map(|oriented| (oriented, EdgeRangeReading::Vertices)),
    )
}

pub(crate) fn polyline_vertex_range(
    geometry: &CurveGeometry,
    ends: &EdgeEnds,
) -> Option<([f64; 2], bool)> {
    let polyline = open_polyline(geometry)?;
    let parameter = |target: Point3| {
        polyline
            .only_foot(target, |_| ends.allowance(ends.positions))
            .map(|foot| foot.parameter)
    };
    let (start, end) = (parameter(ends.positions[0])?, parameter(ends.positions[1])?);
    match start.partial_cmp(&end)? {
        std::cmp::Ordering::Less => Some(([start, end], false)),
        std::cmp::Ordering::Greater => Some(([end, start], true)),
        std::cmp::Ordering::Equal => None,
    }
}

fn open_polyline(geometry: &CurveGeometry) -> Option<DegreeOneSpline<'_>> {
    let SolvedCurveGeometry::Nurbs(nurbs) = geometry.solved()? else {
        return None;
    };
    DegreeOneSpline::of(nurbs).filter(|polyline| !polyline.is_closed())
}

fn intersection_supports<'ir>(
    ir: &'ir CadIr,
    geometry: &CurveGeometry,
    procedural_curve_indices: &Lookup<ProceduralCurveId, usize>,
    surface_indices: &Lookup<SurfaceId, usize>,
) -> Option<[&'ir SurfaceGeometry; 2]> {
    let construction = geometry.procedural_construction()?;
    let procedural = ir
        .geometry
        .procedural_curves
        .get(*procedural_curve_indices.get(construction)?)?;
    let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition() else {
        return None;
    };
    let [first, second] = context.sides().each_ref().map(|side| {
        let support = side.surface.as_ref()?;
        ir.geometry
            .surfaces
            .get(*surface_indices.get(support)?)
            .map(|surface| &surface.geometry)
    });
    Some([first?, second?])
}

fn off_chart_edge_range_with_budget(
    ir: &CadIr,
    edge_geometry_range: &EdgeGeometryRange<'_>,
    procedural_curve_indices: &Lookup<ProceduralCurveId, usize>,
    surface_indices: &Lookup<SurfaceId, usize>,
    curve_point_cache: &mut CurvePointCache,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<ReadEdgeRange>, CodecError> {
    let &EdgeGeometryRange {
        geometry,
        curve,
        range,
        ends,
        procedural_curve: _,
    } = edge_geometry_range;
    let (Some(polyline), Some(supports)) = (
        open_polyline(geometry),
        intersection_supports(ir, geometry, procedural_curve_indices, surface_indices),
    ) else {
        return Ok(None);
    };
    let range = if range[0] > range[1] {
        [range[1], range[0]]
    } else {
        range
    };
    let Some(at) = range_points(range, |parameter| {
        curve_point_cache.point_with_budget(curve, geometry, parameter, geometry_budget)
    })?
    else {
        return Ok(None);
    };
    let positions = ends.positions;
    let allowance = ends.allowance(positions);
    let [Some(start_foot), Some(end_foot)] =
        positions.map(|position| polyline.only_foot(position, |distance| distance + allowance))
    else {
        return Ok(None);
    };
    let feet = EdgeEnds {
        positions: [start_foot.point, end_foot.point],
        ..ends
    };
    let Some((range, reverse_edge)) = feet.orient(range, at) else {
        return Ok(None);
    };
    let along = if reverse_edge {
        [positions[1], positions[0]]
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
            for chart_point in [foot.point, foot.chord_middle] {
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
        EdgeRangeReading::OffChart(at[0].distance(along[0]).max(at[1].distance(along[1]))),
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

pub(crate) struct ProceduralSurfaceSite {
    pub(crate) surface_kind: XtIdentityKind,
    pub(crate) construction_kind: XtIdentityKind,
    pub(crate) annotation: XtAnnotationSite,
    pub(crate) surface_projection: XtProjectionSite,
    pub(crate) construction_projection: XtProjectionSite,
    pub(crate) record_name: &'static str,
}

pub(crate) fn note_carrier(
    annotations: &mut AnnotationBuilder,
    projection: &dyn EmittedProjectionHost,
    source_stream: &StreamHandle,
    id: impl Into<cadmpeg_ir::annotations::AnnotationKey> + Copy,
    pos: usize,
    label: Option<&'static str>,
    site: XtProjectionSite,
) -> Result<(), CodecError> {
    annotations.note(
        id,
        source_stream,
        cadmpeg_core::decode::u64_from_index(pos),
        label,
    );
    write_fields(annotations, projection, site, id)
}

pub(crate) struct CarrierEmitter<'a> {
    pub(crate) ir: &'a mut CadIr,
    pub(crate) annotations: &'a mut AnnotationBuilder,
    pub(crate) scope: &'a XtIdScope,
    pub(crate) source_stream: &'a StreamHandle,
    pub(crate) codec_format: cadmpeg_ir::design::names::CodecId,
    pub(crate) profiles: XtProfiles<'a>,
    pub(crate) projection: &'a dyn EmittedProjectionHost,
}

impl CarrierEmitter<'_> {
    pub(crate) fn procedural_surface(
        &mut self,
        site: &ProceduralSurfaceSite,
        ordinal: usize,
        xmt: u32,
        pos: usize,
    ) -> Result<(SurfaceId, ProceduralSurfaceId), CodecError> {
        let procedural_id: ProceduralSurfaceId = self.scope.id_from_display_kind(
            self.profiles.identity.kind(site.construction_kind),
            self.profiles.identity.carrier_key(ordinal, Some(xmt)),
        )?;
        let surface_id: SurfaceId = self.scope.id_from_display_kind(
            self.profiles.identity.kind(site.surface_kind),
            self.profiles.identity.carrier_key(ordinal, Some(xmt)),
        )?;
        let label = Some(self.profiles.annotation.label(site.annotation));
        note_carrier(
            self.annotations,
            self.projection,
            self.source_stream,
            &surface_id,
            pos,
            label,
            site.surface_projection,
        )?;
        self.ir.geometry.surfaces.push(Surface {
            source_object: Some(SourceObjectAssociation::new(
                self.codec_format.clone(),
                cadmpeg_core::text::NonBlankString::new(format!(
                    "{}:{}-record#{xmt}",
                    self.scope.prefix(),
                    site.record_name,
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
        note_carrier(
            self.annotations,
            self.projection,
            self.source_stream,
            &procedural_id,
            pos,
            label,
            site.construction_projection,
        )?;
        Ok((surface_id, procedural_id))
    }
}

const OFFSET_SURFACE_SITE: ProceduralSurfaceSite = ProceduralSurfaceSite {
    surface_kind: XtIdentityKind::OffsetSurface,
    construction_kind: XtIdentityKind::OffsetConstruction,
    annotation: XtAnnotationSite::OffsetSurface,
    surface_projection: XtProjectionSite::OffsetSurface,
    construction_projection: XtProjectionSite::OffsetConstruction,
    record_name: "offset-surface",
};

pub(crate) struct OffsetEmitter<'a> {
    pub(crate) ir: &'a mut CadIr,
    pub(crate) annotations: &'a mut AnnotationBuilder,
    pub(crate) surfaces_by_xmt: &'a mut BTreeMap<u32, SurfaceId>,
    pub(crate) procedural_admission: &'a mut cadmpeg_ir::brep::procedural::ProceduralIndex,
    pub(crate) saved: &'a BTreeMap<u32, (SurfaceId, f64)>,
    pub(crate) counts: &'a mut XtCarrierCensus,
    pub(crate) scope: &'a XtIdScope,
    pub(crate) source_stream: &'a StreamHandle,
    pub(crate) codec_format: cadmpeg_ir::design::names::CodecId,
    pub(crate) profiles: XtProfiles<'a>,
    pub(crate) projection: &'a dyn EmittedProjectionHost,
}

impl OffsetEmitter<'_> {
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
        let mut emitter = CarrierEmitter {
            ir: self.ir,
            annotations: self.annotations,
            scope: self.scope,
            source_stream: self.source_stream,
            codec_format: self.codec_format.clone(),
            profiles,
            projection: self.projection,
        };
        let (surface_id, procedural_id, cache_fit_tolerance) =
            if let Some((surface, fit_tolerance)) = self.saved.get(&offset.xmt) {
                let procedural_id: ProceduralSurfaceId = self.scope.id_from_display_kind(
                    profiles.identity.kind(XtIdentityKind::OffsetConstruction),
                    profiles.identity.carrier_key(oi, Some(offset.xmt)),
                )?;
                note_carrier(
                    self.annotations,
                    self.projection,
                    self.source_stream,
                    &procedural_id,
                    offset.pos,
                    Some(profiles.annotation.label(OFFSET_SURFACE_SITE.annotation)),
                    OFFSET_SURFACE_SITE.construction_projection,
                )?;
                (surface.clone(), procedural_id, Some(*fit_tolerance))
            } else {
                let (surface_id, procedural_id) =
                    emitter.procedural_surface(&OFFSET_SURFACE_SITE, oi, offset.xmt, offset.pos)?;
                (surface_id, procedural_id, None)
            };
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
        let _attached = self.procedural_admission.add(
            &mut self.ir.geometry,
            &surface_id.clone(),
            procedural,
        )?;
        self.surfaces_by_xmt.insert(offset.xmt, surface_id);
        self.counts.offset_surfaces += 1;
        Ok(true)
    }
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

pub(crate) fn extend_endpoint_witnesses(target: &mut EndpointWitnesses, source: EndpointWitnesses) {
    for (key, witnesses) in source {
        target.entry(key).or_default().extend(witnesses);
    }
}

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

const CLOSED_POLYGON_GAP: f64 = 1.0e-6;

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
        ir.geometry
            .vertices
            .push(Vertex::new(vertex_id.clone(), point.id.clone()));
        free_vertices.push(vertex_id);
    }

    ir.geometry.push_wire_body(
        WireBodyIds {
            body: body_id,
            region: region_id,
            shell: shell_id,
        },
        Vec::new(),
        free_vertices,
    );
    Ok(())
}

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

fn loopless_whole_surface(geometry: &SurfaceGeometry) -> bool {
    match geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(_)) => true,
        _ => closed_surface(geometry),
    }
}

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
    ir.geometry
        .bodies
        .push(Body::new(body.clone(), BodyKind::Solid));
    hierarchy_shells.push((shell, "0".to_owned(), listed));
    Ok(body)
}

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
    let partial_shells: BTreeMap<&ShellId, &str> = hierarchy_shells
        .iter()
        .map(|(shell, key, _)| (shell, key.as_str()))
        .collect();
    let with_partial_face: BTreeSet<ShellId> = ir
        .geometry
        .faces
        .iter()
        .filter(|face| face.loops.is_partial())
        .map(|face| face.shell.clone())
        .collect();
    let mut source_of: BTreeMap<ShellId, ShellId> = BTreeMap::new();
    let mut minted = Ok(());
    ShellArenas {
        faces: &mut ir.geometry.faces,
        loops: &ir.geometry.loops,
        coedges: &ir.geometry.coedges,
        edges: &ir.geometry.edges,
        shells: &mut ir.geometry.shells,
        regions: &mut ir.geometry.regions,
    }
    .split_shells(
        Join::Edge,
        |shell| partial_shells.contains_key(&shell.id) && !with_partial_face.contains(&shell.id),
        |shell, ordinal, _| {
            let key = partial_shells[shell];
            let piece: ShellId = match scope.id_from_display_kind(
                host.profiles.identity.kind(XtIdentityKind::Shell),
                format_args!("{key}.component-{ordinal}"),
            ) {
                Ok(piece) => piece,
                Err(error) => {
                    minted = Err(error);
                    return shell.clone();
                }
            };
            annotations.exactness(&piece, cadmpeg_ir::Exactness::Derived);
            source_of.insert(piece.clone(), shell.clone());
            piece
        },
    );
    minted?;
    for emitted in &mut ir.geometry.shells {
        let source = source_of.get(&emitted.id).unwrap_or(&emitted.id);
        if lost_shells.contains(source) || (derived && any_lost) {
            emitted.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
        }
    }
    for region in &mut ir.geometry.regions {
        let shells: Vec<ShellId> = region.stated_shells().cloned().collect();
        if !shells
            .iter()
            .any(|shell| partial_shells.contains_key(shell))
        {
            continue;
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

/// Takes the kind of each body from its edge uses and faces, as for a body
/// whose BODY record states none (`parasolid.md` §5.3).
pub fn classify_body_kinds(ir: &mut CadIr) {
    let geometry = &mut ir.geometry;
    let surfaces: Lookup<&str, &SurfaceGeometry> = (geometry.surfaces.iter())
        .map(|surface| (surface.id.as_str(), &surface.geometry))
        .collect();
    let open_carriers: Membership<&FaceId> = (geometry.faces.iter())
        .filter(|face| {
            (surfaces.get(face.surface.as_str())).is_none_or(|geometry| !closed_surface(geometry))
        })
        .map(|face| &face.id)
        .collect();
    let kinds = Boundaries {
        bodies: &geometry.bodies,
        regions: &geometry.regions,
        shells: &geometry.shells,
        faces: &geometry.faces,
        surfaces: &geometry.surfaces,
        loops: &geometry.loops,
        coedges: &geometry.coedges,
    }
    .kinds(|face| open_carriers.contains(face), |_| false);
    for (body, kind) in geometry.bodies.iter_mut().zip(kinds) {
        body.kind = kind;
    }
}

/// Whether the whole of a surface bounds a space. The corners of a mesh are its
/// positions: a crease states one place once for each of its normals.
pub(crate) fn closed_surface(geometry: &SurfaceGeometry) -> bool {
    match geometry {
        SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Sphere(_) | SolvedSurfaceGeometry::Torus(_),
        ) => true,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) => {
            surface.u_periodic() && surface.v_periodic()
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(polygonal)) => {
            let mut places = HashMap::new();
            let corners: Vec<usize> = polygonal
                .vertices()
                .iter()
                .map(|vertex| {
                    let place = [vertex.x, vertex.y, vertex.z].map(|value| (value + 0.0).to_bits());
                    let next = places.len();
                    *places.entry(place).or_insert(next)
                })
                .collect();
            let mut sides: BTreeMap<(usize, usize), usize> = BTreeMap::new();
            for triangle in polygonal.triangles() {
                let [Some(a), Some(b), Some(c)] = triangle.map(|index| {
                    let index = usize::try_from(index).ok()?;
                    corners.get(index).copied()
                }) else {
                    return false;
                };
                if a == b || b == c || c == a {
                    continue;
                }
                for (start, end) in [(a, b), (b, c), (c, a)] {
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
