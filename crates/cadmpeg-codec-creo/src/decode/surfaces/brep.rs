// SPDX-License-Identifier: Apache-2.0
//! Native B-rep transfer and FC05 cap-pair cylinders.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use crate::decode::source_carriers::CarrierRecord;
use crate::vecmath::points_agree_within;
use cadmpeg_core::collections::insert_consistent;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    pcurve::{Pcurve, PcurveGeometry},
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, Identity, LoopId, PcurveId, PointId, RegionId,
    ShellId, VertexId,
};
use cadmpeg_ir::math::period::nearest_lift;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::decode::CoverageKey;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, Face, Loop as IrLoop, PcurveUse, Point, Region, Sense, Shell,
    Vertex,
};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::container::ContainerScan;
use crate::coverage;
use crate::topology::{HalfEdgeId, Side};

use super::super::expanded::half_edge_ref;
use super::super::native::annotate;
use super::super::records::CreoFaceAdmissionRejectionRecord;
use super::super::sweep::profiles::line_pcurve;
use super::super::sweep::surfaces::{sampled_sweep_circle_range, SampledCircleRange};
use crate::curve::ChartPaths;
use crate::decode::analytic::carriers::{
    enclosing_loop, geometry_section_record, native_face_orientations, ordered_face_loops,
    ordered_parameter_face_loops, periodic_twin_partners, place_on_containing_turn,
    polygon_strictly_contains_polygon, valid_parameter_polygon,
};
use crate::decode::analytic::edges::{
    direct_line_edge_carrier, full_periodic_conic_edge_parameter_range,
    full_periodic_nurbs_edge_parameter_range, line_edge_parameter_range, orient_line_edge_carrier,
    orient_nonperiodic_conic_edge_carrier, orient_nonperiodic_nurbs_edge_carrier,
    orient_periodic_conic_edge_carrier, periodic_conic_edge_parameter_range, stated_edge_range,
};
use crate::decode::analytic::equations::CarrierEquation;
use crate::decode::analytic::pcurve_geometry::{
    pieces_between_poles, planar_curve_pcurve, revolved_curve_pcurve,
};
use crate::decode::analytic::pcurves::{
    bounded_cylinder_circle_parameter_range, canonicalized_pcurve_endpoints,
    pcurve_backed_periodic_conic_parameter_range, unique_oriented_native_pcurve, NamedSurfaces,
    NativePcurveCandidates,
};
use crate::decode::analytic::vertices::{
    solve_topological_vertices, TopologicalVertexSolveDiagnostics,
};
use crate::plane::PlaneEquation;
use crate::uniqueness::{ExactIdPositions, NumberedIdentityPositions};
use cadmpeg_core::decode::exactly_one;

use super::NativeSurfaceNamespaces;

mod cone_generator;
mod cylinder_intersection;
mod fillet_intersection;
mod fitted_curve;
mod quilts;
mod regions;
mod ruled_boundaries;
mod ruling_slits;
mod sampled_curve;
mod stated_regions;

const EPS_PARAMETER_AGREE: f64 = 1.0e-9;
const EPS_GEOMETRY_AGREE: f64 = 1.0e-9;
const POLAR_NEGATIVE_RADIAL_LIMIT: f64 = 1.0e-9;
const CHORD_ARC_SAMPLE_COUNT: u32 = 16;
const GEOMETRY_CHART_SAMPLE_COUNT: u32 = 24;
const EPS_GEOMETRY_CHART_AGREE: f64 = 1.0e-6;
const EPS_FULL_TURN_AGREE: f64 = 1.0e-10;
const FACE_REJECTION_SAMPLE_LIMIT: usize = 4;

#[derive(Clone, Copy)]
pub(in crate::decode) struct NativeBrepInputs<'a> {
    pub(in crate::decode) carriers: &'a crate::decode::analytic::carriers::PlacedCarrierState<'a>,
    pub(in crate::decode) derived_intersections: &'a BTreeSet<CurveId>,
    pub(in crate::decode) nurbs_endpoints: &'a BTreeSet<CurveId>,
}
const FACE_REJECTION_OPERAND_SAMPLE_LIMIT: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in super::super) enum FaceAdmissionRejection {
    MissingSurfaceCarrier,
    MissingOrientation,
    AmbiguousSurfaceCarrier,
    MissingLoops,
    UnresolvedBoundaryVertices,
    AmbiguousBoundaryCurve,
    TwoEdgeParameterProof,
    LoopOrdering,
}

impl FaceAdmissionRejection {
    pub(in super::super) const ALL: [Self; 8] = [
        Self::MissingSurfaceCarrier,
        Self::MissingOrientation,
        Self::AmbiguousSurfaceCarrier,
        Self::MissingLoops,
        Self::UnresolvedBoundaryVertices,
        Self::AmbiguousBoundaryCurve,
        Self::TwoEdgeParameterProof,
        Self::LoopOrdering,
    ];

    pub(in super::super) const fn names(self) -> FaceAdmissionRejectionNames {
        let (key, label, coverage) = match self {
            Self::MissingSurfaceCarrier => (
                "missing_surface_carrier",
                "missing surface carrier",
                coverage::BREP_REJECTED_FACE_MISSING_SURFACE_CARRIER_COUNT,
            ),
            Self::MissingOrientation => (
                "missing_orientation",
                "missing orientation",
                coverage::BREP_REJECTED_FACE_MISSING_ORIENTATION_COUNT,
            ),
            Self::AmbiguousSurfaceCarrier => (
                "ambiguous_surface_carrier",
                "ambiguous surface carrier",
                coverage::BREP_REJECTED_FACE_AMBIGUOUS_SURFACE_CARRIER_COUNT,
            ),
            Self::MissingLoops => (
                "missing_loops",
                "missing loops",
                coverage::BREP_REJECTED_FACE_MISSING_LOOPS_COUNT,
            ),
            Self::UnresolvedBoundaryVertices => (
                "unresolved_boundary_vertices",
                "unresolved boundary vertices",
                coverage::BREP_REJECTED_FACE_UNRESOLVED_BOUNDARY_VERTICES_COUNT,
            ),
            Self::AmbiguousBoundaryCurve => (
                "ambiguous_boundary_curve",
                "ambiguous boundary curve",
                coverage::BREP_REJECTED_FACE_AMBIGUOUS_BOUNDARY_CURVE_COUNT,
            ),
            Self::TwoEdgeParameterProof => (
                "two_edge_parameter_proof",
                "two-edge parameter proof",
                coverage::BREP_REJECTED_FACE_TWO_EDGE_PARAMETER_PROOF_COUNT,
            ),
            Self::LoopOrdering => (
                "loop_ordering",
                "loop ordering",
                coverage::BREP_REJECTED_FACE_LOOP_ORDERING_COUNT,
            ),
        };
        FaceAdmissionRejectionNames {
            key,
            label,
            coverage,
        }
    }
}

pub(in super::super) struct FaceAdmissionRejectionNames {
    key: &'static str,
    pub(in super::super) label: &'static str,
    coverage: CoverageKey,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in super::super) struct FaceAdmissionDetail {
    pub(in super::super) face_id: u32,
    pub(in super::super) boundary_half_edges: Vec<HalfEdgeId>,
    pub(in super::super) vertex_ids: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) struct FaceAdmissionDiagnostic {
    reason: FaceAdmissionRejection,
    detail: FaceAdmissionDetail,
}

impl FaceAdmissionDetail {
    fn face(face_id: u32) -> Self {
        Self {
            face_id,
            boundary_half_edges: Vec::new(),
            vertex_ids: Vec::new(),
        }
    }

    fn unresolved_boundary(
        face_id: u32,
        loops: &[&crate::topology::Loop],
        edge_vertices: &BTreeMap<u32, [u32; 2]>,
        incidence: &BTreeMap<HalfEdgeId, &crate::topology::HalfEdgeVertexIncidence>,
    ) -> Self {
        let mut detail = Self::face(face_id);
        for half_edge in loops.iter().flat_map(|lp| lp.half_edges().iter()) {
            if edge_vertices.contains_key(&half_edge.curve_id) {
                continue;
            }
            if detail.boundary_half_edges.len() < FACE_REJECTION_OPERAND_SAMPLE_LIMIT {
                detail.boundary_half_edges.push(*half_edge);
            }
            if let Some(binding) = incidence.get(half_edge) {
                if detail.vertex_ids.len() < FACE_REJECTION_OPERAND_SAMPLE_LIMIT
                    && !detail.vertex_ids.contains(&binding.start_vertex_id.get())
                {
                    detail.vertex_ids.push(binding.start_vertex_id.get());
                }
                if let Some(end_vertex_id) = binding.end_vertex_id {
                    if detail.vertex_ids.len() < FACE_REJECTION_OPERAND_SAMPLE_LIMIT
                        && !detail.vertex_ids.contains(&end_vertex_id.get())
                    {
                        detail.vertex_ids.push(end_vertex_id.get());
                    }
                }
            }
        }
        detail
    }
}

#[derive(Debug, Default, PartialEq)]
pub(in super::super) struct BrepTransferDiagnostics {
    pub(in super::super) rejected_extrusion_bodies: Vec<(BodyId, String)>,
    pub(in super::super) candidate_face_count: usize,
    pub(in super::super) admitted_face_count: usize,
    pub(in super::super) emitted_face_count: usize,
    pub(in super::super) boundary_curve_count: usize,
    pub(in super::super) boundary_curve_missing_incidence_count: usize,
    pub(in super::super) boundary_curve_unsolved_vertex_count: usize,
    pub(in super::super) vertex_solve: TopologicalVertexSolveDiagnostics,
    pub(in super::super) face_rejection_diagnostics: Vec<FaceAdmissionDiagnostic>,
    pub(in super::super) legacy_nonvisible_face_reference_count: usize,
    pub(in super::super) body_count_mismatch: bool,
    pub(in super::super) legacy_body_ownership_ambiguous: bool,
    pub(in super::super) empty_component_count: usize,
    pub(in super::super) admitted_component_count: usize,
    pub(in super::super) selected_body_count: Option<usize>,
    pub(in super::super) gated_faces: BTreeMap<FaceId, Vec<Identity>>,
}

impl BrepTransferDiagnostics {
    fn reject_face(&mut self, reason: FaceAdmissionRejection, face_id: u32) {
        self.reject_face_with_detail(reason, FaceAdmissionDetail::face(face_id));
    }

    fn reject_face_with_detail(
        &mut self,
        reason: FaceAdmissionRejection,
        detail: FaceAdmissionDetail,
    ) {
        self.face_rejection_diagnostics
            .push(FaceAdmissionDiagnostic { reason, detail });
    }

    pub(in super::super) fn evidence(
        &self,
        reason: FaceAdmissionRejection,
    ) -> (usize, impl Iterator<Item = &FaceAdmissionDetail>) {
        let matching = self
            .face_rejection_diagnostics
            .iter()
            .filter(move |diagnostic| diagnostic.reason == reason);
        (
            matching.clone().count(),
            matching
                .take(FACE_REJECTION_SAMPLE_LIMIT)
                .map(|diagnostic| &diagnostic.detail),
        )
    }

    pub(in super::super) fn rejected_faces(
        &self,
    ) -> Result<Vec<(FaceId, &'static str)>, cadmpeg_core::CodecError> {
        let mut faces = BTreeMap::new();
        for diagnostic in &self.face_rejection_diagnostics {
            faces
                .entry(diagnostic.detail.face_id)
                .or_insert(diagnostic.reason.names().key);
        }
        faces
            .into_iter()
            .map(|(face, reason)| {
                crate::identity::compose_checked(&crate::identity::VISIBGEOM_FACE, face)
                    .map(|face| (face, reason))
            })
            .collect()
    }

    pub(in super::super) fn face_admission_rejection_records(
        &self,
    ) -> Vec<CreoFaceAdmissionRejectionRecord> {
        let mut records = Vec::new();
        for diagnostic in &self.face_rejection_diagnostics {
            let detail = &diagnostic.detail;
            let id = format!("creo:brep:face_admission_rejection#{}", detail.face_id);
            let mut boundary_half_edges = Vec::new();
            boundary_half_edges.extend(
                detail
                    .boundary_half_edges
                    .iter()
                    .copied()
                    .map(half_edge_ref),
            );
            let mut vertex_ids = Vec::new();
            vertex_ids.extend_from_slice(&detail.vertex_ids);
            records.push(CreoFaceAdmissionRejectionRecord {
                id,
                face_id: detail.face_id,
                reason: diagnostic.reason.names().key,
                boundary_half_edges,
                vertex_ids,
            });
        }
        records
    }

    pub(in super::super) fn record_coverage(
        &self,
        coverage: &mut cadmpeg_ir::report::decode::Coverage,
    ) {
        coverage.record(
            coverage::BREP_CANDIDATE_FACE_COUNT,
            self.candidate_face_count,
        );
        coverage.record(coverage::BREP_ADMITTED_FACE_COUNT, self.admitted_face_count);
        coverage.record(coverage::BREP_EMITTED_FACE_COUNT, self.emitted_face_count);
        coverage.record(
            coverage::BREP_BOUNDARY_CURVE_COUNT,
            self.boundary_curve_count,
        );
        coverage.record(
            coverage::BREP_BOUNDARY_CURVE_MISSING_INCIDENCE_COUNT,
            self.boundary_curve_missing_incidence_count,
        );
        coverage.record(
            coverage::BREP_BOUNDARY_CURVE_UNSOLVED_VERTEX_COUNT,
            self.boundary_curve_unsolved_vertex_count,
        );
        if self.legacy_nonvisible_face_reference_count > 0 {
            coverage.record(
                coverage::BREP_LEGACY_NONVISIBLE_FACE_REFERENCE_COUNT,
                self.legacy_nonvisible_face_reference_count,
            );
        }
        coverage.record(
            coverage::BREP_VERTEX_TOPOLOGICAL_COUNT,
            self.vertex_solve.topological_vertices,
        );
        coverage.record(
            coverage::BREP_VERTEX_CARRIER_INCIDENT_COUNT,
            self.vertex_solve.carrier_incident_vertices,
        );
        coverage.record(
            coverage::BREP_VERTEX_CARRIER_PAIR_INTERSECTION_CANDIDATE_COUNT,
            self.vertex_solve.carrier_pair_candidates,
        );
        coverage.record(
            coverage::BREP_VERTEX_CARRIER_TRIPLE_INTERSECTION_CANDIDATE_COUNT,
            self.vertex_solve.carrier_triple_candidates,
        );
        coverage.record(
            coverage::BREP_VERTEX_CARRIER_VALID_INTERSECTION_CANDIDATE_COUNT,
            self.vertex_solve.carrier_valid_candidates,
        );
        if let Some(zero_candidates) = self
            .vertex_solve
            .carrier_no_geometric_candidate_vertices
            .checked_add(self.vertex_solve.carrier_no_valid_candidate_vertices)
        {
            coverage.record(
                coverage::BREP_VERTEX_CARRIER_ZERO_CANDIDATE_COUNT,
                zero_candidates,
            );
        }
        if self.vertex_solve.carrier_no_geometric_candidate_vertices != 0 {
            coverage.record(
                coverage::BREP_VERTEX_CARRIER_NO_GEOMETRIC_CANDIDATE_COUNT,
                self.vertex_solve.carrier_no_geometric_candidate_vertices,
            );
        }
        if self.vertex_solve.carrier_no_valid_candidate_vertices != 0 {
            coverage.record(
                coverage::BREP_VERTEX_CARRIER_NO_VALID_CANDIDATE_COUNT,
                self.vertex_solve.carrier_no_valid_candidate_vertices,
            );
        }
        coverage.record(
            coverage::BREP_VERTEX_CARRIER_AMBIGUOUS_CANDIDATE_COUNT,
            self.vertex_solve.carrier_ambiguous_candidate_vertices,
        );
        coverage.record(
            coverage::BREP_VERTEX_CARRIER_POINT_COUNT,
            self.vertex_solve.carrier_points,
        );
        coverage.record(
            coverage::BREP_PCURVE_RECORD_COUNT,
            self.vertex_solve.pcurve.records,
        );
        coverage.record(
            coverage::BREP_PCURVE_PATH_COUNT,
            self.vertex_solve.pcurve.paths(),
        );
        let pcurve = &self.vertex_solve.pcurve;
        if pcurve.inactive_paths > 0
            || pcurve.inactive_records > 0
            || pcurve.partial_records > 0
            || pcurve.topology_mismatch_records > 0
        {
            coverage.record(
                coverage::BREP_PCURVE_INACTIVE_PATH_COUNT,
                pcurve.inactive_paths,
            );
            coverage.record(
                coverage::BREP_PCURVE_INACTIVE_RECORD_COUNT,
                pcurve.inactive_records,
            );
            coverage.record(
                coverage::BREP_PCURVE_PARTIAL_RECORD_COUNT,
                pcurve.partial_records,
            );
            coverage.record(
                coverage::BREP_PCURVE_TOPOLOGY_MISMATCH_RECORD_COUNT,
                pcurve.topology_mismatch_records,
            );
        }
        coverage.record(
            coverage::BREP_PCURVE_MISSING_SURFACE_PATH_COUNT,
            self.vertex_solve.pcurve.missing_surfaces,
        );
        coverage.record(
            coverage::BREP_PCURVE_UNEVALUABLE_PATH_COUNT,
            self.vertex_solve.pcurve.unevaluable_paths,
        );
        coverage.record(
            coverage::BREP_PCURVE_MAPPED_PATH_COUNT,
            self.vertex_solve.pcurve.mapped_paths,
        );
        if pcurve.carrier_validated_paths > 0
            || pcurve.carrier_rejected_paths > 0
            || pcurve.carrier_unknown_paths() > 0
            || pcurve.carrier_rejected_records > 0
        {
            coverage.record(
                coverage::BREP_PCURVE_CARRIER_VALIDATED_PATH_COUNT,
                pcurve.carrier_validated_paths,
            );
            coverage.record(
                coverage::BREP_PCURVE_CARRIER_REJECTED_PATH_COUNT,
                pcurve.carrier_rejected_paths,
            );
            coverage.record(
                coverage::BREP_PCURVE_CARRIER_UNKNOWN_PATH_COUNT,
                pcurve.carrier_unknown_paths(),
            );
            coverage.record(
                coverage::BREP_PCURVE_CARRIER_UNKNOWN_MISSING_SURFACE_PATH_COUNT,
                pcurve.carrier_unknown_missing_surface_paths,
            );
            coverage.record(
                coverage::BREP_PCURVE_CARRIER_UNKNOWN_MISSING_CARRIER_PATH_COUNT,
                pcurve.carrier_unknown_missing_carrier_paths,
            );
            coverage.record(
                coverage::BREP_PCURVE_CARRIER_UNKNOWN_UNSUPPORTED_PAIR_PATH_COUNT,
                pcurve.carrier_unknown_unsupported_pair_paths,
            );
            coverage.record(
                coverage::BREP_PCURVE_CARRIER_UNKNOWN_PARALLEL_PLANE_PATH_COUNT,
                pcurve.carrier_unknown_parallel_plane_paths,
            );
            coverage.record(
                coverage::BREP_PCURVE_CARRIER_UNKNOWN_UNSUPPORTED_PATH_COUNT,
                pcurve.carrier_unknown_unsupported_path_paths,
            );
            coverage.record(
                coverage::BREP_PCURVE_CARRIER_REJECTED_RECORD_COUNT,
                pcurve.carrier_rejected_records,
            );
        }
        coverage.record(
            coverage::BREP_PCURVE_UNMAPPED_RECORD_COUNT,
            self.vertex_solve.pcurve.unmapped_records,
        );
        coverage.record(
            coverage::BREP_PCURVE_INCONSISTENT_RECORD_COUNT,
            self.vertex_solve.pcurve.inconsistent_records,
        );
        coverage.record(
            coverage::BREP_PCURVE_ACCEPTED_RECORD_COUNT,
            self.vertex_solve.pcurve.accepted_records,
        );
        coverage.record(
            coverage::BREP_PCURVE_COMPLETE_RECORD_COUNT,
            self.vertex_solve.pcurve.complete_records,
        );
        if self.vertex_solve.pcurve.two_chart_records > 0 {
            coverage.record(
                coverage::BREP_PCURVE_TWO_CHART_RECORD_COUNT,
                self.vertex_solve.pcurve.two_chart_records,
            );
            coverage.record(
                coverage::BREP_PCURVE_TWO_CHART_MAPPED_RECORD_COUNT,
                self.vertex_solve.pcurve.two_chart_mapped_records(),
            );
            coverage.record(
                coverage::BREP_PCURVE_TWO_CHART_COMPLETE_RECORD_COUNT,
                self.vertex_solve.pcurve.two_chart_complete_records,
            );
            coverage.record(
                coverage::BREP_PCURVE_TWO_CHART_PARTIAL_RECORD_COUNT,
                self.vertex_solve.pcurve.two_chart_partial_records,
            );
            coverage.record(
                coverage::BREP_PCURVE_TWO_CHART_MISSING_SURFACE_PATH_COUNT,
                self.vertex_solve.pcurve.two_chart_missing_surface_paths,
            );
            coverage.record(
                coverage::BREP_PCURVE_TWO_CHART_UNEVALUABLE_PATH_COUNT,
                self.vertex_solve.pcurve.two_chart_unevaluable_paths,
            );
            coverage.record(
                coverage::BREP_PCURVE_TWO_CHART_SURFACE_MISMATCH_RECORD_COUNT,
                self.vertex_solve.pcurve.two_chart_surface_mismatch_records,
            );
            coverage.record(
                coverage::BREP_PCURVE_TWO_CHART_NO_SAMPLE_RECORD_COUNT,
                self.vertex_solve.pcurve.two_chart_no_sample_records,
            );
            coverage.record(
                coverage::BREP_PCURVE_TWO_CHART_UNMAPPED_RECORD_COUNT,
                self.vertex_solve.pcurve.two_chart_unmapped_records,
            );
        }
        coverage.record(
            coverage::BREP_PCURVE_CONFLICTING_CURVE_COUNT,
            self.vertex_solve.pcurve.conflicting_curves,
        );
        coverage.record(
            coverage::BREP_VERTEX_PCURVE_ENDPOINT_EVIDENCE_COUNT,
            self.vertex_solve.pcurve.evidence,
        );
        coverage.record(
            coverage::BREP_VERTEX_COMPLETE_PCURVE_ENDPOINT_EVIDENCE_COUNT,
            self.vertex_solve.pcurve.complete_evidence,
        );
        coverage.record(
            coverage::BREP_VERTEX_PCURVE_CONSTRAINT_COUNT,
            self.vertex_solve.pcurve_constraints,
        );
        if self.vertex_solve.pcurve_fixed_endpoint_conflicts > 0 {
            coverage.record(
                coverage::BREP_VERTEX_PCURVE_FIXED_ENDPOINT_CONFLICT_COUNT,
                self.vertex_solve.pcurve_fixed_endpoint_conflicts,
            );
        }
        if self.vertex_solve.pcurve_ambiguous_endpoint_vertices > 0 {
            coverage.record(
                coverage::BREP_VERTEX_PCURVE_AMBIGUOUS_ENDPOINT_VERTEX_COUNT,
                self.vertex_solve.pcurve_ambiguous_endpoint_vertices,
            );
        }
        coverage.record(
            coverage::BREP_VERTEX_DIRECTED_ENDPOINT_ASSIGNMENT_COUNT,
            self.vertex_solve.directed_endpoint_assignments,
        );
        coverage.record(
            coverage::BREP_VERTEX_DIRECTED_ENDPOINT_CONFLICT_COUNT,
            self.vertex_solve.directed_endpoint_conflicts,
        );
        coverage.record(
            coverage::BREP_VERTEX_NURBS_ENDPOINT_CONSTRAINT_COUNT,
            self.vertex_solve.nurbs_endpoint_constraints,
        );
        coverage.record(
            coverage::BREP_VERTEX_ANALYTIC_DOMAIN_COUNT,
            self.vertex_solve.analytic_domain_vertices,
        );
        coverage.record(
            coverage::BREP_VERTEX_SOLVED_COUNT,
            self.vertex_solve.solved_vertices,
        );
        coverage.record(
            coverage::BREP_REJECTED_FACE_COUNT,
            self.face_rejection_diagnostics.len(),
        );
        for reason in FaceAdmissionRejection::ALL {
            coverage.record(reason.names().coverage, self.evidence(reason).0);
        }
        coverage.record(
            coverage::BREP_BODY_COUNT_MISMATCH_COUNT,
            usize::from(self.body_count_mismatch),
        );
        coverage.record(
            coverage::BREP_LEGACY_BODY_OWNERSHIP_AMBIGUOUS_COUNT,
            usize::from(self.legacy_body_ownership_ambiguous),
        );
        coverage.record(
            coverage::BREP_EMPTY_COMPONENT_COUNT,
            self.empty_component_count,
        );
        coverage.record(
            coverage::BREP_ADMITTED_COMPONENT_COUNT,
            self.admitted_component_count,
        );
        coverage.record(
            coverage::BREP_SELECTED_BODY_COUNT,
            self.selected_body_count.unwrap_or_default(),
        );
        coverage.record(
            coverage::BREP_SELECTED_BODY_COUNT_UNRESOLVED,
            usize::from(self.selected_body_count.is_none()),
        );
    }
}

#[derive(Debug, Default, PartialEq)]
pub(in super::super) struct NativeBrepTransferSummary {
    pub(in super::super) topological_point_count: usize,
    pub(in super::super) native_topological_edge_count: usize,
    pub(in super::super) diagnostics: BrepTransferDiagnostics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct FaceRegionKey {
    source: u32,
    outer: Option<HalfEdgeId>,
}

impl From<u32> for FaceRegionKey {
    fn from(source: u32) -> Self {
        Self {
            source,
            outer: None,
        }
    }
}

impl std::fmt::Display for FaceRegionKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.source)?;
        if let Some(outer) = self.outer {
            write!(
                formatter,
                ":region:{}:{}",
                outer.curve_id,
                outer.side.index()
            )?;
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
struct NeutralShellSpec {
    faces: Vec<FaceRegionKey>,
    wire_curves: BTreeSet<u32>,
}

impl NeutralShellSpec {
    fn is_empty(&self) -> bool {
        self.faces.is_empty() && self.wire_curves.is_empty()
    }
}

fn report_incomplete_compact_frame_components(
    scan: &ContainerScan,
    eligible_faces: &BTreeMap<u32, Vec<&crate::topology::Loop>>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    for component in &scan.topology.face_components {
        let has_compact_frame = scan.planes.local_systems.iter().any(|frame| {
            frame.layout == Some(crate::scalar::PlaneSupportFrameLayout::CompactRotation)
                && component.face_ids().contains(&frame.surface_id)
        });
        if !has_compact_frame
            || component
                .face_ids()
                .iter()
                .all(|face| eligible_faces.contains_key(face))
        {
            continue;
        }
        let missing: Vec<_> = component
            .face_ids()
            .iter()
            .filter(|face| !eligible_faces.contains_key(face))
            .copied()
            .collect();
        losses.push(crate::loss::CreoLossCode::BrepCompactFrameComponentUnresolved.note(
            format!("source component has unresolved faces {missing:?}; its admitted face set is incomplete"),
        ));
    }
}

fn retain_complete_compact_frame_boundary_components(
    scan: &ContainerScan,
    eligible_faces: &mut BTreeMap<u32, Vec<&crate::topology::Loop>>,
    (ir, model_curves): (&CadIr, &NumberedIdentityPositions),
    source_carriers: &crate::decode::source_carriers::SourceUnitCarriers,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    for component in &scan.topology.face_components {
        let has_compact_frame = scan.planes.local_systems.iter().any(|frame| {
            frame.layout == Some(crate::scalar::PlaneSupportFrameLayout::CompactRotation)
                && component.face_ids().contains(&frame.surface_id)
        });
        if !has_compact_frame {
            continue;
        }
        for face in component.face_ids() {
            let Some(loops) = eligible_faces.get(face) else {
                continue;
            };
            let unresolved_curves: BTreeSet<_> = loops
                .iter()
                .flat_map(|lp| lp.half_edges())
                .map(|edge| edge.curve_id)
                .filter(|curve_id| {
                    let curve = model_curves
                        .unique(*curve_id)
                        .map(|position| &ir.geometry.curves[position]);
                    !curve.is_some_and(|curve| {
                        source_carriers
                            .curve_geometry(curve)
                            .solved()
                            .is_some_and(|geometry| {
                                !matches!(geometry, SolvedCurveGeometry::Unknown { .. })
                            })
                    })
                })
                .collect();
            if !unresolved_curves.is_empty() {
                eligible_faces.remove(face);
                losses.push(crate::loss::CreoLossCode::BrepCompactFrameBoundaryUnresolved.note(
                    format!("source face {face} retained as native: boundary curves {unresolved_curves:?} require unique solved carriers"),
                ));
            }
        }
    }
}

fn admitted_face_components<'a>(
    scan: &'a ContainerScan,
    eligible_face_ids: &BTreeSet<u32>,
) -> Vec<&'a crate::topology::FaceComponent> {
    let mut admitted = Vec::new();
    if !matches!(
        scan.framing.layout,
        crate::container::Layout::LegacyAscii(_)
    ) {
        admitted.extend(&scan.topology.face_components);
        return admitted;
    }
    for component in &scan.topology.face_components {
        if component
            .face_ids()
            .iter()
            .any(|face_id| eligible_face_ids.contains(face_id))
        {
            admitted.push(component);
        }
    }
    admitted
}

fn is_neutral_face_reference(
    scan: &ContainerScan,
    namespaces: &NativeSurfaceNamespaces,
    face_id: u32,
) -> bool {
    let construction_plane = scan.planes.datums.iter().any(|plane| plane.id == face_id)
        || scan
            .planes
            .datum_frames
            .iter()
            .any(|plane| plane.row.id == face_id)
        || scan
            .planes
            .datum_boundary_planes
            .iter()
            .any(|plane| plane.row.id == face_id && !plane.admitted)
        || scan
            .surfaces
            .nonvisible_rows
            .iter()
            .any(|row| row.id == face_id && row.kind == crate::surface::SurfaceKind::Plane);
    namespaces.is_visible(face_id)
        || (!construction_plane
            && !matches!(
                scan.framing.layout,
                crate::container::Layout::LegacyAscii(_)
            ))
}

fn merge_body_components(components: Vec<NeutralShellSpec>) -> Vec<NeutralShellSpec> {
    let mut components = components.into_iter();
    let Some(mut first) = components.next() else {
        return Vec::new();
    };
    for component in components {
        first.faces.extend(component.faces);
        for curve_id in component.wire_curves {
            first.wire_curves.insert(curve_id);
        }
    }
    let merged = vec![first];
    merged
}

struct OwnedBodyComponents {
    bodies: Vec<NeutralShellSpec>,
    unowned_faces: Vec<u32>,
    non_body_faces: Vec<u32>,
    owned_curves: BTreeSet<u32>,
    /// Curves of the components that stay native.
    native_curves: BTreeSet<u32>,
}

fn inferred_owner_loss(
    scan: &ContainerScan,
    face_id: u32,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let root = scan.framing.solid_geometry_root?;
    let row = scan
        .surfaces
        .row_owners
        .iter()
        .find(|row| row.surface_id == face_id)
        .or_else(|| {
            let partner = periodic_twin_partners(scan).get(&face_id).copied()?;
            scan.surfaces
                .row_owners
                .iter()
                .find(|row| row.surface_id == partner)
        })?;
    Some(crate::loss::CreoLossCode::TopologyRowOwnersInferred.note(format!(
        "assumption: surface row {} at byte {} has owner {:?} in the single-solid layout rooted at {root}; the row states no owner",
        row.surface_id, row.offset, row.owner
    )).with_entity(crate::identity::text(&crate::identity::VISIBGEOM_SURFACE, row.surface_id)))
}

fn explicit_unowned_faces(scan: &ContainerScan, face_ids: &BTreeSet<u32>) -> BTreeSet<u32> {
    use crate::surface::owners::SurfaceOwner;

    let surface_rows = cadmpeg_core::decode::unique_btree_index(
        scan.surfaces.rows.iter().map(|row| (row.id, row.offset)),
    );
    let owners = cadmpeg_core::decode::unique_btree_index(
        scan.surfaces
            .row_owners
            .iter()
            .map(|row| ((row.surface_id, row.offset), row.owner)),
    );
    let twin_partners = periodic_twin_partners(scan);
    face_ids
        .iter()
        .copied()
        .filter(|face_id| {
            let row_face = if surface_rows.contains_key(face_id) {
                *face_id
            } else if let Some(partner) = twin_partners.get(face_id) {
                *partner
            } else {
                return false;
            };
            let Some(Some(offset)) = surface_rows.get(&row_face) else {
                return false;
            };
            owners.get(&(row_face, *offset)) == Some(&Some(SurfaceOwner::Unowned))
        })
        .collect()
}

#[derive(PartialEq, Eq, Hash)]
enum Shared {
    Curve(u32),
    Vertex(u32),
}

fn exclude_carrier_only_shells(
    namespaces: &NativeSurfaceNamespaces<'_>,
    eligible_faces: &mut BTreeMap<u32, Vec<&crate::topology::Loop>>,
    face_regions: &mut BTreeMap<u32, Vec<Vec<&crate::topology::Loop>>>,
    edge_vertices: &BTreeMap<u32, [u32; 2]>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> BTreeSet<u32> {
    let faces: Vec<u32> = eligible_faces.keys().copied().collect();
    let curves = |loops: &[&crate::topology::Loop]| -> Vec<u32> {
        let half_edges = loops.iter().flat_map(|lp| lp.half_edges());
        half_edges.map(|half_edge| half_edge.curve_id).collect()
    };
    let uses = eligible_faces
        .values()
        .enumerate()
        .flat_map(|(face, loops)| {
            curves(loops).into_iter().flat_map(move |curve| {
                let ends = edge_vertices.get(&curve).copied().into_iter().flatten();
                std::iter::once(Shared::Curve(curve))
                    .chain(ends.map(Shared::Vertex))
                    .map(move |shared| (face, shared))
            })
        });
    let mut excluded = BTreeSet::new();
    let mut removed_curves = BTreeSet::new();
    for group in disjoint_set::groups(&disjoint_set::labels(faces.len(), uses)) {
        let group: Vec<u32> = group.into_iter().map(|face| faces[face]).collect();
        if group.iter().all(|face_id| !namespaces.is_visible(*face_id)) {
            let loops = group
                .iter()
                .filter_map(|face_id| eligible_faces.get(face_id));
            removed_curves.extend(loops.flat_map(|loops| curves(loops)));
            excluded.extend(group);
        }
    }
    eligible_faces.retain(|face_id, _| !excluded.contains(face_id));
    face_regions.retain(|face_id, _| !excluded.contains(face_id));
    losses.extend(excluded.iter().map(|face_id| {
        crate::loss::CreoLossCode::TopologyNonBodyComponent.note(format!(
            "source face {face_id} belongs to a non-visible or active-datum carrier shell with no material body face; its topology remains native"
        ))
    }));
    removed_curves
}

struct ExcludedFaces<'a> {
    faces: BTreeSet<u32>,
    loop_curves: BTreeSet<u32>,
    body_loop_curves: BTreeSet<u32>,
    quilts: quilts::QuiltBodies<'a>,
}

fn quilt_face_loss(face_id: u32) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::CreoLossCode::TopologyNonBodyComponent.note(format!(
        "source face {face_id} belongs to a quilt-owned surface component; its topology remains native"
    ))
}

fn exclude_explicit_unowned_faces<'a>(
    scan: &ContainerScan,
    eligible_faces: &mut BTreeMap<u32, Vec<&'a crate::topology::Loop>>,
    face_regions: &mut BTreeMap<u32, Vec<Vec<&'a crate::topology::Loop>>>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> ExcludedFaces<'a> {
    let face_ids: BTreeSet<_> = eligible_faces.keys().copied().collect();
    let unowned_faces = explicit_unowned_faces(scan, &face_ids);
    let quilt_faces: BTreeSet<_> = scan
        .surfaces
        .quilt_geometry_ids
        .intersection(&face_ids)
        .filter(|face| {
            !scan.surfaces.row_owners.iter().any(|row| {
                row.surface_id == **face
                    && matches!(row.owner, crate::surface::owners::SurfaceOwner::Body(_))
            })
        })
        .copied()
        .collect();
    let excluded_faces: BTreeSet<_> = unowned_faces.union(&quilt_faces).copied().collect();
    losses.extend(
        excluded_faces
            .iter()
            .filter_map(|face| inferred_owner_loss(scan, *face)),
    );
    let quilts =
        quilts::QuiltBodies::from_faces(&scan.surfaces.quilt_bodies, eligible_faces, face_regions);
    let mut unowned_loop_curves = BTreeSet::new();
    let mut body_loop_curves = BTreeSet::new();
    for (face_id, loops) in eligible_faces.iter() {
        let curve_ids = if excluded_faces.contains(face_id) {
            &mut unowned_loop_curves
        } else {
            &mut body_loop_curves
        };
        curve_ids.extend(
            loops
                .iter()
                .flat_map(|lp| lp.half_edges().iter().map(|half_edge| half_edge.curve_id)),
        );
    }
    eligible_faces.retain(|face_id, _| !excluded_faces.contains(face_id));
    face_regions.retain(|face_id, _| !excluded_faces.contains(face_id));
    losses.extend(
        unowned_faces
            .iter()
            .filter(|_| scan.framing.solid_geometry_root.is_none())
            .map(|face_id| {
                crate::loss::CreoLossCode::TopologyExplicitUnownedSurface.note(format!(
                    "source face {face_id} has no body or quilt owner; its topology remains native"
                ))
            }),
    );
    losses.extend(
        quilt_faces
            .iter()
            .filter(|face_id| !quilts.contains(**face_id))
            .map(|face_id| quilt_face_loss(*face_id)),
    );
    ExcludedFaces {
        faces: excluded_faces,
        loop_curves: unowned_loop_curves,
        body_loop_curves,
        quilts,
    }
}

fn curve_belongs_to_material_body(
    curve_id: u32,
    curve_faces: &BTreeMap<u32, [u32; 2]>,
    unowned_loop_curves: &BTreeSet<u32>,
    body_loop_curves: &BTreeSet<u32>,
    unowned_faces: &BTreeSet<u32>,
) -> bool {
    if body_loop_curves.contains(&curve_id) {
        return true;
    }
    let unowned_loop = unowned_loop_curves.contains(&curve_id);
    let unowned_owner = curve_faces.get(&curve_id).is_some_and(|faces| {
        let mut bounded = faces.iter().copied().filter(|face_id| *face_id != 0);
        bounded
            .next()
            .is_some_and(|first| unowned_faces.contains(&first))
            && bounded.all(|face_id| unowned_faces.contains(&face_id))
    });
    !(unowned_loop || unowned_owner)
}

fn retain_body_topology(
    admitted_components: &mut Vec<&crate::topology::FaceComponent>,
    body_components: &mut Vec<NeutralShellSpec>,
    neutral_edge_curves: &mut BTreeSet<u32>,
    curve_faces: &BTreeMap<u32, [u32; 2]>,
    unowned_loop_curves: &BTreeSet<u32>,
    body_loop_curves: &BTreeSet<u32>,
    unowned_faces: &BTreeSet<u32>,
) {
    for component in body_components.iter_mut() {
        component.wire_curves.retain(|curve_id| {
            curve_belongs_to_material_body(
                *curve_id,
                curve_faces,
                unowned_loop_curves,
                body_loop_curves,
                unowned_faces,
            )
        });
    }
    neutral_edge_curves.retain(|curve_id| {
        curve_belongs_to_material_body(
            *curve_id,
            curve_faces,
            unowned_loop_curves,
            body_loop_curves,
            unowned_faces,
        )
    });
    let mut kept_components = Vec::new();
    let mut kept_specs = Vec::new();
    for (component, spec) in admitted_components
        .iter()
        .copied()
        .zip(body_components.drain(..))
    {
        let explicitly_unowned = component
            .face_ids()
            .iter()
            .all(|face_id| unowned_faces.contains(face_id));
        if explicitly_unowned && spec.faces.is_empty() && spec.wire_curves.is_empty() {
            continue;
        }
        kept_components.push(component);
        kept_specs.push(spec);
    }
    *admitted_components = kept_components;
    *body_components = kept_specs;
}

fn surface_owned_body_components(
    scan: &ContainerScan,
    admitted_components: &[&crate::topology::FaceComponent],
    body_components: &[NeutralShellSpec],
    selected_body_count: Option<usize>,
    unowned_face_ids: &BTreeSet<u32>,
) -> Option<OwnedBodyComponents> {
    use crate::surface::owners::SurfaceOwner;
    let visible_rows =
        cadmpeg_core::decode::unique_btree_index(scan.surfaces.rows.iter().map(|row| (row.id, ())));
    let mut owners = BTreeMap::<u32, Option<SurfaceOwner>>::new();
    for row in &scan.surfaces.row_owners {
        insert_consistent(&mut owners, row.surface_id, row.owner);
    }
    let inferred_wires = scan.framing.solid_geometry_root.is_some();
    let namespaces = NativeSurfaceNamespaces::new(scan);
    let nonvisible_faces: BTreeSet<u32> = scan
        .surfaces
        .nonvisible_rows
        .iter()
        .map(|row| row.id)
        .collect();
    let unique_datum_cylinders =
        crate::uniqueness::UniqueById::new(&scan.planes.datum_cylinders, |cylinder| cylinder.id);
    let face_is_non_body_row = |face: u32| match visible_rows.get(&face) {
        Some(Some(())) => matches!(
            owners.get(&face).copied(),
            Some(Some(SurfaceOwner::Quilt(_)))
        ),
        Some(_) => false,
        None => {
            nonvisible_faces.contains(&face)
                || unique_datum_cylinders.get(face).is_some()
                || namespaces.active_plane(face).is_some()
        }
    };
    let mut groups = BTreeMap::<u32, NeutralShellSpec>::new();
    let mut unowned_faces = Vec::new();
    let mut non_body_faces = Vec::new();
    let mut owned_curves = BTreeSet::new();
    let mut native_curves = BTreeSet::new();
    let twin_partners = periodic_twin_partners(scan);
    let owner_row = |face: u32| match twin_partners.get(&face) {
        Some(partner) if !visible_rows.contains_key(&face) => *partner,
        _ => face,
    };
    let has_no_body_owner = |face: u32| {
        let row_face = owner_row(face);
        face_is_non_body_row(row_face)
            || owners.get(&row_face) == Some(&Some(SurfaceOwner::Unowned))
    };
    let half_edge_incidence: BTreeMap<_, _> = scan
        .topology
        .half_edge_vertex_incidence
        .iter()
        .map(|binding| (binding.half_edge, binding))
        .collect();
    let mut loop_curves_by_face = BTreeMap::<u32, BTreeSet<u32>>::new();
    let mut loop_vertices_by_face = BTreeMap::<u32, BTreeSet<u32>>::new();
    for lp in &scan.topology.loops {
        let Some(face_id) = lp.face_id() else {
            continue;
        };
        let curves = loop_curves_by_face.entry(face_id.get()).or_default();
        let vertices = loop_vertices_by_face.entry(face_id.get()).or_default();
        for half_edge in lp.half_edges() {
            curves.insert(half_edge.curve_id);
            if let Some(binding) = half_edge_incidence.get(half_edge) {
                vertices.insert(binding.start_vertex_id.get());
                if let Some(end) = binding.end_vertex_id {
                    vertices.insert(end.get());
                }
            }
        }
    }
    for (component, spec) in admitted_components.iter().zip(body_components) {
        let faces = component.face_ids();
        if spec.faces.is_empty() && spec.wire_curves.is_empty() {
            let body_owned = |face: &u32| {
                matches!(
                    owners.get(&owner_row(*face)),
                    Some(Some(SurfaceOwner::Body(_)))
                )
            };
            let has_visible_row = faces.iter().any(|face| visible_rows.contains_key(face));
            let has_no_body =
                !faces.iter().any(body_owned) && faces.iter().any(|face| has_no_body_owner(*face));
            if has_no_body || !has_visible_row {
                native_curves.extend(component.curve_ids());
            }
            continue;
        }
        if faces.iter().all(|face| !visible_rows.contains_key(face)) {
            let retained = if faces.iter().all(|face| face_is_non_body_row(*face)) {
                &mut non_body_faces
            } else {
                &mut unowned_faces
            };
            retained.extend(spec.faces.iter().map(|face| face.source));
            native_curves.extend(component.curve_ids());
            continue;
        }
        let mut body = None;
        let mut body_face = false;
        let mut non_body_face = false;
        let admitted_sources: BTreeSet<u32> = spec.faces.iter().map(|face| face.source).collect();
        let faces_to_own: Vec<u32> = if admitted_sources.is_empty() {
            faces.to_vec()
        } else {
            admitted_sources.iter().copied().collect()
        };
        let mut carrier_sources = BTreeSet::new();
        let mut body_owned_sources = BTreeSet::new();
        for face in &faces_to_own {
            let row_face = if visible_rows.contains_key(face) {
                Some(*face)
            } else {
                twin_partners.get(face).copied()
            };
            let carrier_without_visible_row = row_face.is_none()
                && (nonvisible_faces.contains(face)
                    || namespaces.active_plane(*face).is_some()
                    || unique_datum_cylinders.get(*face).is_some());
            if unowned_face_ids.contains(face) {
                continue;
            }
            if carrier_without_visible_row {
                if admitted_sources.contains(face) {
                    carrier_sources.insert(*face);
                }
                continue;
            }
            let row_face = match row_face {
                Some(row_face) => row_face,
                None if inferred_wires && admitted_sources.is_empty() => continue,
                None => return None,
            };
            let (Some(Some(())), Some(owner)) =
                (visible_rows.get(&row_face), owners.get(&row_face).copied())
            else {
                return None;
            };
            match owner {
                Some(SurfaceOwner::Body(id)) => {
                    body_face = true;
                    if admitted_sources.contains(face) {
                        body_owned_sources.insert(*face);
                    }
                    if *body.get_or_insert(id) != id {
                        return None;
                    }
                }
                Some(SurfaceOwner::Quilt(_) | SurfaceOwner::Unowned)
                    if inferred_wires && admitted_sources.is_empty() => {}
                None | Some(SurfaceOwner::Quilt(_) | SurfaceOwner::Unowned) => {
                    non_body_face = true;
                }
            }
        }
        if body_face && non_body_face {
            return None;
        }
        if !body_face {
            let retained = if faces.iter().all(|face| face_is_non_body_row(*face)) {
                &mut non_body_faces
            } else {
                &mut unowned_faces
            };
            retained.extend(spec.faces.iter().map(|face| face.source));
            native_curves.extend(component.curve_ids());
            continue;
        }
        let excluded_sources = if carrier_sources.is_empty() {
            BTreeSet::new()
        } else {
            let sources: Vec<u32> = admitted_sources.iter().copied().collect();
            let uses = sources.iter().enumerate().flat_map(|(position, face)| {
                let curves = loop_curves_by_face.get(face).into_iter().flatten();
                let vertices = loop_vertices_by_face.get(face).into_iter().flatten();
                curves
                    .map(|curve| Shared::Curve(*curve))
                    .chain(vertices.map(|vertex| Shared::Vertex(*vertex)))
                    .map(move |shared| (position, shared))
            });
            disjoint_set::groups(&disjoint_set::labels(sources.len(), uses))
                .into_iter()
                .map(|group| group.into_iter().map(|position| sources[position]))
                .filter(|group| !group.clone().any(|face| body_owned_sources.contains(&face)))
                .flatten()
                .filter(|face| carrier_sources.contains(face))
                .collect()
        };
        let mut retained_loop_curves = BTreeSet::new();
        for face in &spec.faces {
            if !excluded_sources.contains(&face.source) {
                if let Some(curves) = loop_curves_by_face.get(&face.source) {
                    retained_loop_curves.extend(curves.iter().copied());
                }
            }
        }
        let mut excluded_loop_curves = BTreeSet::new();
        for face in &excluded_sources {
            if let Some(curves) = loop_curves_by_face.get(face) {
                excluded_loop_curves.extend(curves.iter().copied());
            }
        }
        let dropped_curves: BTreeSet<u32> = excluded_loop_curves
            .difference(&retained_loop_curves)
            .copied()
            .collect();
        non_body_faces.extend(excluded_sources.iter().copied());
        native_curves.extend(&dropped_curves);
        let group = groups.entry(body?).or_insert_with(|| NeutralShellSpec {
            faces: Vec::new(),
            wire_curves: BTreeSet::new(),
        });
        group.faces.extend(
            spec.faces
                .iter()
                .filter(|face| !excluded_sources.contains(&face.source))
                .copied(),
        );
        group.wire_curves.extend(
            spec.wire_curves
                .iter()
                .filter(|curve| !dropped_curves.contains(curve))
                .copied(),
        );
        owned_curves.extend(
            component
                .curve_ids()
                .iter()
                .filter(|curve| !dropped_curves.contains(curve))
                .copied(),
        );
    }
    (!groups.is_empty()
        && selected_body_count.is_some_and(|count| groups.len() <= count)
        && groups
            .values()
            .all(|group| !group.faces.is_empty() || !group.wire_curves.is_empty()))
    .then_some(())?;
    unowned_faces.sort_unstable();
    unowned_faces.dedup();
    non_body_faces.sort_unstable();
    non_body_faces.dedup();
    Some(OwnedBodyComponents {
        bodies: groups.into_values().collect(),
        unowned_faces,
        non_body_faces,
        owned_curves,
        native_curves,
    })
}

impl OwnedBodyComponents {
    fn native_face_losses(&self) -> impl Iterator<Item = cadmpeg_ir::report::loss::LossNote> + '_ {
        let unowned = self.unowned_faces.iter().map(|face_id| {
            crate::loss::CreoLossCode::TopologyUnownedComponent.note(format!(
                "source face {face_id} retained as native: no face of its component has a visible surface row that names an owning body"
            ))
        });
        let non_body = self.non_body_faces.iter().map(|face_id| {
            crate::loss::CreoLossCode::TopologyNonBodyComponent.note(format!(
                "source face {face_id} retained as native: its component names a quilt owner or only non-visible/active-datum rows"
            ))
        });
        unowned.chain(non_body)
    }
}

fn legacy_body_ownership_is_unambiguous(scan: &ContainerScan, component_count: usize) -> bool {
    !matches!(
        scan.framing.layout,
        crate::container::Layout::LegacyAscii(_)
    ) || scan.framing.declared_body_count.is_some()
        || scan.framing.first_quilt_ptr == Some(0)
        || component_count <= 1
}

fn split_neutral_component_shells(
    faces: &[FaceRegionKey],
    wire_curves: &BTreeSet<u32>,
    face_vertices: &BTreeMap<FaceRegionKey, BTreeSet<u32>>,
    edge_vertices: &BTreeMap<u32, [u32; 2]>,
) -> Vec<NeutralShellSpec> {
    let faces: BTreeSet<FaceRegionKey> = faces.iter().copied().collect();
    let faces: Vec<FaceRegionKey> = faces.into_iter().collect();
    let uses = faces.iter().enumerate().flat_map(|(position, face)| {
        face_vertices[face]
            .iter()
            .map(move |vertex| (position, vertex))
    });
    let mut shell_specs: Vec<NeutralShellSpec> =
        disjoint_set::groups(&disjoint_set::labels(faces.len(), uses))
            .into_iter()
            .map(|group| NeutralShellSpec {
                faces: group.into_iter().map(|position| faces[position]).collect(),
                wire_curves: BTreeSet::new(),
            })
            .collect();
    let shell_of_vertex: BTreeMap<u32, usize> = shell_specs
        .iter()
        .enumerate()
        .flat_map(|(index, shell)| {
            shell
                .faces
                .iter()
                .flat_map(|face| &face_vertices[face])
                .map(move |vertex| (*vertex, index))
        })
        .collect();
    let mut unattached_wire_curves = BTreeSet::new();
    for curve_id in wire_curves {
        let shells: BTreeSet<usize> = edge_vertices[curve_id]
            .iter()
            .filter_map(|vertex| shell_of_vertex.get(vertex).copied())
            .collect();
        if let Some(index) = exactly_one(shells.into_iter()) {
            shell_specs[index].wire_curves.insert(*curve_id);
        } else {
            unattached_wire_curves.insert(*curve_id);
        }
    }
    if !unattached_wire_curves.is_empty() {
        shell_specs.push(NeutralShellSpec {
            faces: Vec::new(),
            wire_curves: unattached_wire_curves,
        });
    }
    shell_specs
}

fn component_is_closed(
    component_face_curves: &BTreeSet<u32>,
    emitted_half_edges: &BTreeSet<HalfEdgeId>,
    half_edges: &BTreeMap<HalfEdgeId, &crate::topology::HalfEdge>,
    faces: &[FaceRegionKey],
) -> bool {
    let sources: BTreeSet<u32> = faces.iter().map(|face| face.source).collect();
    component_face_curves.iter().all(|curve_id| {
        let emitted = emitted_half_edges
            .range(
                HalfEdgeId {
                    curve_id: *curve_id,
                    side: Side::Zero,
                }..=HalfEdgeId {
                    curve_id: *curve_id,
                    side: Side::One,
                },
            )
            .any(|half_edge| half_edges.contains_key(half_edge));
        emitted
            && [Side::Zero, Side::One].into_iter().all(|side| {
                half_edges
                    .get(&HalfEdgeId {
                        curve_id: *curve_id,
                        side,
                    })
                    .and_then(|half_edge| half_edge.face_id)
                    .is_some_and(|face_id| sources.contains(&face_id.get()))
            })
    })
}

fn resolve_complementary_semicircle_ranges(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    ir: &mut CadIr,
    model_curves: &NumberedIdentityPositions,
    solved_vertices: &BTreeMap<u32, [f64; 3]>,
    edge_vertices: &BTreeMap<u32, [u32; 2]>,
    source_carriers: &mut crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<Vec<(u32, cadmpeg_ir::scalar::IncreasingParameterInterval)>, cadmpeg_core::CodecError> {
    struct Pending {
        curve_id: u32,
        position: usize,
        points: [[f64; 3]; 2],
        interior: [f64; 3],
    }
    let mut pending = Vec::new();
    for lp in &scan.topology.loops {
        let [first, second] = lp.half_edges() else {
            continue;
        };
        if first.curve_id == second.curve_id {
            continue;
        }
        let (Some(first_pos), Some(second_pos)) = (
            model_curves.unique(first.curve_id),
            model_curves.unique(second.curve_id),
        ) else {
            continue;
        };
        let (Some(first_curve), Some(second_curve)) = (
            ir.geometry.curves.get(first_pos),
            ir.geometry.curves.get(second_pos),
        ) else {
            continue;
        };
        let (missing_id, missing_pos, partner_id, partner_pos, partner_range) =
            match (first_curve.parameter_range, second_curve.parameter_range) {
                (None, Some(range)) => (
                    first.curve_id,
                    first_pos,
                    second.curve_id,
                    second_pos,
                    range,
                ),
                (Some(range), None) => (
                    second.curve_id,
                    second_pos,
                    first.curve_id,
                    first_pos,
                    range,
                ),
                _ => continue,
            };
        let partner_geometry = source_carriers.curve_geometry(&ir.geometry.curves[partner_pos]);
        let Some(SolvedCurveGeometry::Circle(partner_circle)) = partner_geometry.solved() else {
            continue;
        };
        let missing_geometry = source_carriers.curve_geometry(&ir.geometry.curves[missing_pos]);
        let Some(SolvedCurveGeometry::Circle(missing_circle)) = missing_geometry.solved() else {
            continue;
        };
        if !points_are_geometrically_coincident(partner_circle.center(), missing_circle.center())
            || !scalar_values_agree(partner_circle.radius().get(), missing_circle.radius().get())
            || !vectors_are_parallel(
                *partner_circle.frame().axis().as_raw(),
                *missing_circle.frame().axis().as_raw(),
            )
        {
            continue;
        }
        let [start, end] = partner_range.endpoints();
        if !scalar_values_agree(end - start, std::f64::consts::PI) {
            continue;
        }
        let Some([start_vertex, end_vertex]) = edge_vertices.get(&missing_id).copied() else {
            continue;
        };
        let (Some(start_point), Some(end_point)) = (
            solved_vertices.get(&start_vertex).copied(),
            solved_vertices.get(&end_vertex).copied(),
        ) else {
            continue;
        };
        let distinct = |ends: [u32; 2]| (ends[0] != ends[1]).then(|| BTreeSet::from(ends));
        if edge_vertices
            .get(&partner_id)
            .and_then(|ends| distinct(*ends))
            .is_none_or(|ends| distinct([start_vertex, end_vertex]) != Some(ends))
        {
            continue;
        }
        let center = <[f64; 3]>::from(partner_circle.center().get());
        let axis = <[f64; 3]>::from(*partner_circle.frame().axis().as_raw());
        let reference = <[f64; 3]>::from(*partner_circle.frame().reference().as_raw());
        let second = crate::vecmath::cross(axis, reference);
        let angle = f64::midpoint(start, end);
        let radius = partner_circle.radius().get();
        let midpoint: [f64; 3] = std::array::from_fn(|axis| {
            center[axis] + radius * (angle.cos() * reference[axis] + angle.sin() * second[axis])
        });
        let interior: [f64; 3] = std::array::from_fn(|axis| 2.0 * center[axis] - midpoint[axis]);
        pending.push(Pending {
            curve_id: missing_id,
            position: missing_pos,
            points: [start_point, end_point],
            interior,
        });
    }
    let mut resolved = Vec::new();
    for Pending {
        curve_id,
        position,
        points,
        interior,
    } in pending
    {
        let mut geometry = source_carriers
            .curve_geometry(&ir.geometry.curves[position])
            .clone();
        let Some(range) = periodic_conic_edge_parameter_range(ctx, &geometry, points, interior)?
        else {
            continue;
        };
        let Some(oriented) = orient_periodic_conic_edge_carrier(ctx, &mut geometry, range, points)?
        else {
            continue;
        };
        let Some(interval) = cadmpeg_ir::scalar::IncreasingParameterInterval::new(oriented) else {
            continue;
        };
        source_carriers.replace_curve_geometry(ctx, &mut ir.geometry.curves[position], geometry)?;
        ir.geometry.curves[position].parameter_range = Some(interval);
        resolved.push((curve_id, interval));
    }
    Ok(resolved)
}

struct PlanarLoopCircleIndex<'a> {
    model_curves: &'a NumberedIdentityPositions,
    surface_positions: &'a crate::decode::analytic::pcurves::ModelSurfacePositions,
    native_pcurves: &'a NativePcurveCandidates,
    chart_paths: &'a ChartPaths<'a>,
    refused_revolution_ranges: &'a BTreeSet<u32>,
    existing_ranges: &'a BTreeMap<u32, cadmpeg_ir::scalar::IncreasingParameterInterval>,
    solved_vertices: &'a BTreeMap<u32, [f64; 3]>,
    edge_vertices: &'a BTreeMap<u32, [u32; 2]>,
}

fn resolve_planar_loop_circle_ranges(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    index: &PlanarLoopCircleIndex<'_>,
    source_carriers: &mut crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<Vec<(u32, cadmpeg_ir::scalar::IncreasingParameterInterval)>, cadmpeg_core::CodecError> {
    let mut curve_faces = BTreeMap::<u32, [u32; 2]>::new();
    for row in scan.curves.joined_topology_rows() {
        curve_faces.insert(
            row.id,
            row.faces
                .map(|face| face.map_or(0, std::num::NonZeroU32::get)),
        );
    }
    let multi_loop_faces = cadmpeg_core::decode::repeated_keys(
        scan.topology
            .loops
            .iter()
            .filter_map(crate::topology::Loop::face_id),
    );
    let mut candidate_curves = BTreeSet::new();
    for lp in &scan.topology.loops {
        let is_multi_loop_face = lp
            .face_id()
            .is_some_and(|face_id| multi_loop_faces.contains(&face_id));
        if lp.half_edges().len() != 2 && !is_multi_loop_face {
            continue;
        }
        for half_edge in lp.half_edges() {
            let cid = half_edge.curve_id;
            if index.refused_revolution_ranges.contains(&cid)
                || index.existing_ranges.contains_key(&cid)
            {
                continue;
            }
            let Some(pos) = index.model_curves.unique(cid) else {
                continue;
            };
            let Some(curve) = ir.geometry.curves.get(pos) else {
                continue;
            };
            if curve.parameter_range.is_none()
                && matches!(
                    source_carriers.curve_geometry(curve).solved(),
                    Some(SolvedCurveGeometry::Circle(_))
                )
            {
                candidate_curves.insert(cid);
            }
        }
    }
    let mut resolved = Vec::new();
    for curve_id in candidate_curves {
        let Some(position) = index.model_curves.unique(curve_id) else {
            continue;
        };
        if ir.geometry.curves[position].parameter_range.is_some() {
            continue;
        }
        let Some(faces) = curve_faces.get(&curve_id).copied() else {
            continue;
        };
        let Some([start_vertex, end_vertex]) = index.edge_vertices.get(&curve_id).copied() else {
            continue;
        };
        let (Some(start_point), Some(end_point)) = (
            index.solved_vertices.get(&start_vertex).copied(),
            index.solved_vertices.get(&end_vertex).copied(),
        ) else {
            continue;
        };
        let points = [start_point, end_point];
        let mut geometry = source_carriers
            .curve_geometry(&ir.geometry.curves[position])
            .clone();
        let mut range = pcurve_backed_periodic_conic_parameter_range(
            ctx,
            &mut geometry,
            (curve_id, faces),
            index.native_pcurves,
            (&ir.geometry.surfaces, index.surface_positions),
            points,
            source_carriers,
        )?;
        if range.is_none() {
            range =
                crate::decode::analytic::pcurves::sampled_pcurve_periodic_conic_parameter_range(
                    ctx,
                    index.chart_paths.of(curve_id),
                    &mut geometry,
                    (&ir.geometry.surfaces, index.surface_positions),
                    points,
                    source_carriers,
                )?;
        }
        let Some(interval) = range.and_then(cadmpeg_ir::scalar::IncreasingParameterInterval::new)
        else {
            continue;
        };
        source_carriers.replace_curve_geometry(ctx, &mut ir.geometry.curves[position], geometry)?;
        ir.geometry.curves[position].parameter_range = Some(interval);
        resolved.push((curve_id, interval));
    }
    Ok(resolved)
}

fn parameter_points_agree(first: [f64; 2], second: [f64; 2]) -> bool {
    points_agree_within(first, second, EPS_PARAMETER_AGREE)
}

fn curve_geometry_is_typed_nonlinear(geometry: &SolvedCurveGeometry) -> bool {
    matches!(
        geometry.unplaced(),
        SolvedCurveGeometry::Circle(_)
            | SolvedCurveGeometry::Ellipse(_)
            | SolvedCurveGeometry::Parabola(_)
            | SolvedCurveGeometry::Hyperbola(_)
            | SolvedCurveGeometry::Nurbs(_)
    )
}

fn scalar_values_agree(first: f64, second: f64) -> bool {
    if !first.is_finite() || !second.is_finite() {
        return false;
    }
    let scale = first.abs().max(second.abs()).max(1.0);
    (first - second).abs() <= EPS_GEOMETRY_AGREE * scale
}

fn points_are_geometrically_coincident(
    first: cadmpeg_ir::scalar::FinitePoint3,
    second: cadmpeg_ir::scalar::FinitePoint3,
) -> bool {
    let (first, second) = (first.get(), second.get());
    let scale = [first.x, first.y, first.z, second.x, second.y, second.z]
        .into_iter()
        .map(f64::abs)
        .fold(1.0, f64::max);
    first.distance(second) <= EPS_GEOMETRY_AGREE * scale
}

fn vectors_are_parallel(first: Vector3, second: Vector3) -> bool {
    let scale = first.norm() * second.norm();
    scale.is_finite() && scale > 0.0 && first.cross(second).norm() <= EPS_GEOMETRY_AGREE * scale
}

#[derive(Clone, Copy)]
struct NativeCircleLoop {
    center: cadmpeg_ir::scalar::FinitePoint3,
    axis: Vector3,
    radius: f64,
}

#[derive(Clone, Copy)]
struct NativeCurveEvidence<'a> {
    model_curves: &'a [Curve],
    curve_positions: &'a NumberedIdentityPositions,
    source_carriers: &'a crate::decode::source_carriers::SourceUnitCarriers,
}

impl<'a> NativeCurveEvidence<'a> {
    fn model_curve(&self, curve_id: u32) -> Option<&'a Curve> {
        self.curve_positions
            .unique(curve_id)
            .map(|position| &self.model_curves[position])
    }

    fn typed_nonlinear(&self, curve_id: u32) -> Option<&'a Curve> {
        self.model_curve(curve_id).filter(|curve| {
            self.source_carriers
                .curve_geometry(curve)
                .solved()
                .is_some_and(curve_geometry_is_typed_nonlinear)
        })
    }
}

/// A face, and what places the edges of its loops on it.
#[derive(Clone, Copy)]
struct FaceBoundary<'a> {
    face_id: u32,
    surface: &'a SurfaceGeometry,
    incidence: &'a BTreeMap<HalfEdgeId, &'a crate::topology::HalfEdgeVertexIncidence>,
    vertices: &'a BTreeMap<u32, [f64; 3]>,
    native_pcurves: &'a NativePcurveCandidates,
    chart_paths: &'a ChartPaths<'a>,
    curves: NativeCurveEvidence<'a>,
}

/// The corners of a loop on the plane of its face, and the ends of its edges.
struct ProjectedRing {
    polygon: Vec<[f64; 2]>,
    world: Vec<[[f64; 3]; 2]>,
}

impl FaceBoundary<'_> {
    fn ends(&self, half_edge: HalfEdgeId) -> Option<[[f64; 3]; 2]> {
        self.incidence.get(&half_edge)?.ends(self.vertices)
    }

    fn projected_ring(&self, lp: &crate::topology::Loop) -> Option<ProjectedRing> {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = self.surface else {
            return None;
        };
        let normal = plane.frame().axis().as_raw();
        let origin = plane.origin().get();
        let project = |point: [f64; 3]| {
            let point = Point3::from(point);
            let delta = point.vector_from(origin);
            (delta.dot(*normal).abs() <= EPS_GEOMETRY_AGREE * delta.norm().max(1.0))
                .then_some(())?;
            let uv = cadmpeg_ir::eval::analytic_surface_parameters(self.surface, point)?.get();
            Some([uv.u, uv.v])
        };
        let mut polygon = Vec::new();
        let mut finishes = Vec::new();
        let mut world = Vec::new();
        for half_edge in lp.half_edges() {
            let ends = self.ends(*half_edge)?;
            let [start, end] = ends.map(project);
            polygon.push(start?);
            finishes.push(end?);
            world.push(ends);
        }
        finishes
            .iter()
            .zip(polygon.iter().cycle().skip(1))
            .all(|(end, next)| parameter_points_agree(*end, *next))
            .then_some(ProjectedRing { polygon, world })
    }

    /// The points between the ends of an edge that stand for its curve, or
    /// `None` when the curve has no arc between them. A line needs no points.
    fn interior_points(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        curve: &Curve,
        ends: [[f64; 3]; 2],
    ) -> Result<Option<Vec<[f64; 3]>>, cadmpeg_core::CodecError> {
        let geometry = self.curves.source_carriers.curve_geometry(curve);
        let Some((oriented, [first, last])) = oriented_chart_curve(ctx, curve, geometry, ends)?
        else {
            return Ok(None);
        };
        if matches!(
            oriented,
            CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
        ) {
            return Ok(Some(Vec::new()));
        }
        (1..GEOMETRY_CHART_SAMPLE_COUNT)
            .map(|index| {
                let fraction = f64::from(index) / f64::from(GEOMETRY_CHART_SAMPLE_COUNT);
                let parameter = first + fraction * (last - first);
                let point =
                    cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        cadmpeg_ir::eval::decode::curve_point(ctx, &oriented, parameter),
                    )?)?;
                Ok(point.map(|point| point.get().into()))
            })
            .collect()
    }

    /// Adds the start of an edge and the chart points along its typed curve to
    /// `polygon`. The edge stays a chord when no curve places it.
    fn push_edge(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        half_edge: HalfEdgeId,
        ends: [[f64; 3]; 2],
        polygon: &mut Vec<[f64; 2]>,
        start: [f64; 2],
    ) -> Result<(), cadmpeg_core::CodecError> {
        polygon.push(start);
        let Some(curve) = self.curves.typed_nonlinear(half_edge.curve_id) else {
            return Ok(());
        };
        let chord = polygon.len();
        for point in self
            .interior_points(ctx, curve, ends)?
            .into_iter()
            .flatten()
        {
            let Some(chart) = geometry_chart_point(ctx, self.surface, point)? else {
                polygon.truncate(chord);
                break;
            };
            push_unwrapped_chart_point(self.surface, polygon, chart);
        }
        Ok(())
    }
}

/// The loops with the one at `outer` moved to the front.
fn outer_loop_first<'a>(
    loops: &[&'a crate::topology::Loop],
    outer: usize,
) -> Vec<&'a crate::topology::Loop> {
    let mut ordered = loops.to_vec();
    ordered[..=outer].rotate_right(1);
    ordered
}

fn native_circle_loop_geometry(
    lp: &crate::topology::Loop,
    evidence: NativeCurveEvidence<'_>,
) -> Option<NativeCircleLoop> {
    let [first, second] = lp.half_edges() else {
        return None;
    };
    if first.curve_id == second.curve_id {
        return None;
    }
    let first = evidence.model_curve(first.curve_id)?;
    let second = evidence.model_curve(second.curve_id)?;
    let (
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve_2)),
    ) = (
        evidence.source_carriers.curve_geometry(first),
        evidence.source_carriers.curve_geometry(second),
    )
    else {
        return None;
    };
    let first_center = circle_curve.center();
    let first_axis = circle_curve.frame().axis().as_raw();
    let first_radius = circle_curve.radius().get();
    let second_center = circle_curve_2.center();
    let second_axis = circle_curve_2.frame().axis().as_raw();
    let second_radius = circle_curve_2.radius().get();
    if !scalar_values_agree(first_radius, second_radius)
        || !points_are_geometrically_coincident(first_center, second_center)
        || !vectors_are_parallel(*first_axis, *second_axis)
    {
        return None;
    }
    Some(NativeCircleLoop {
        center: first_center,
        axis: *first_axis,
        radius: first_radius,
    })
}

fn ordered_two_edge_circle_loops<'a>(
    loops: &[&'a crate::topology::Loop],
    polygons: &[Vec<[f64; 2]>],
    surface: &SurfaceGeometry,
    evidence: NativeCurveEvidence<'_>,
) -> Option<Vec<&'a crate::topology::Loop>> {
    // Among three nested circles the innermost one bounds a region of its own.
    if loops.len() != 2 || polygons.len() != 2 {
        return None;
    }
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) = surface else {
        return None;
    };
    let origin = plane_surface.origin().get();
    let normal = plane_surface.frame().axis().as_raw();
    let mut circle_loops = Vec::new();
    for lp in loops {
        let circle = native_circle_loop_geometry(lp, evidence)?;
        circle_loops.push(circle);
    }
    let normal_length = normal.norm();
    if !normal_length.is_finite() || normal_length <= 0.0 {
        return None;
    }
    let reference = circle_loops[0];
    if circle_loops.iter().any(|circle| {
        let center = circle.center.get();
        let center_scale = reference
            .radius
            .max(circle.radius)
            .max(1.0)
            .max(center.x.abs())
            .max(center.y.abs())
            .max(center.z.abs());
        let distance_from_surface = center.vector_from(origin).dot(*normal).abs();
        !points_are_geometrically_coincident(circle.center, reference.center)
            || !vectors_are_parallel(circle.axis, reference.axis)
            || !vectors_are_parallel(circle.axis, *normal)
            || distance_from_surface > EPS_GEOMETRY_AGREE * normal_length * center_scale
    }) {
        return None;
    }
    let center_uv = cadmpeg_ir::eval::analytic_surface_parameters(surface, reference.center.get())?;
    let center_uv = cadmpeg_ir::math::Point2::from(center_uv);
    for (circle, polygon) in circle_loops.iter().zip(polygons) {
        let [first, second] = polygon.as_slice() else {
            return None;
        };
        if [first[0], first[1], second[0], second[1]]
            .into_iter()
            .any(|value| !value.is_finite())
        {
            return None;
        }
        let first_delta = [first[0] - center_uv.u, first[1] - center_uv.v];
        let second_delta = [second[0] - center_uv.u, second[1] - center_uv.v];
        let radius_squared = circle.radius * circle.radius;
        let first_radius_squared =
            first_delta[0].mul_add(first_delta[0], first_delta[1] * first_delta[1]);
        let second_radius_squared =
            second_delta[0].mul_add(second_delta[0], second_delta[1] * second_delta[1]);
        let endpoints_dot =
            first_delta[0].mul_add(second_delta[0], first_delta[1] * second_delta[1]);
        if !scalar_values_agree(first_radius_squared, radius_squared)
            || !scalar_values_agree(second_radius_squared, radius_squared)
            || !scalar_values_agree(endpoints_dot, -radius_squared)
        {
            return None;
        }
    }
    for (index, first) in circle_loops.iter().enumerate() {
        let next_index = index.checked_add(1)?;
        if circle_loops
            .iter()
            .skip(next_index)
            .any(|second| scalar_values_agree(first.radius, second.radius))
        {
            return None;
        }
    }
    let mut order = Vec::new();
    for index in 0..loops.len() {
        order.push(index);
    }
    order.as_mut_slice().sort_by(|first, second| {
        circle_loops[*second]
            .radius
            .total_cmp(&circle_loops[*first].radius)
    });
    let mut ordered = Vec::new();
    for index in order {
        ordered.push(loops[index]);
    }
    Some(ordered)
}

fn planar_circle_loop_parameters(
    lp: &crate::topology::Loop,
    polygon: &[[f64; 2]],
    surface: &SurfaceGeometry,
    evidence: NativeCurveEvidence<'_>,
) -> Option<([f64; 2], f64)> {
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = surface else {
        return None;
    };
    let circle = native_circle_loop_geometry(lp, evidence)?;
    let normal = plane.frame().axis().as_raw();
    let origin = plane.origin().get();
    let center = circle.center.get();
    let scale = circle
        .radius
        .max(1.0)
        .max(center.x.abs())
        .max(center.y.abs())
        .max(center.z.abs());
    (vectors_are_parallel(circle.axis, *normal)
        && center.vector_from(origin).dot(*normal).abs() <= EPS_GEOMETRY_AGREE * scale)
        .then_some(())?;
    let center_uv = cadmpeg_ir::eval::analytic_surface_parameters(surface, center)?.get();
    let center_uv = [center_uv.u, center_uv.v];
    let [first, second] = polygon else {
        return None;
    };
    let first = [first[0] - center_uv[0], first[1] - center_uv[1]];
    let second = [second[0] - center_uv[0], second[1] - center_uv[1]];
    let radius_squared = circle.radius * circle.radius;
    (scalar_values_agree(
        first[0].mul_add(first[0], first[1] * first[1]),
        radius_squared,
    ) && scalar_values_agree(
        second[0].mul_add(second[0], second[1] * second[1]),
        radius_squared,
    ) && scalar_values_agree(
        first[0].mul_add(second[0], first[1] * second[1]),
        -radius_squared,
    ))
    .then_some((center_uv, circle.radius))
}

fn proved_circle_loop_parameters(
    lp: &crate::topology::Loop,
    polygon: &[[f64; 2]],
    surface: &SurfaceGeometry,
    evidence: NativeCurveEvidence<'_>,
) -> Option<([f64; 2], f64)> {
    let bounded = lp.half_edges().iter().any(|edge| {
        evidence
            .model_curve(edge.curve_id)
            .is_some_and(|curve| curve.parameter_range.is_some())
    });
    if bounded {
        bounded_planar_circle_loop_parameters(lp, polygon, surface, evidence)
    } else {
        planar_circle_loop_parameters(lp, polygon, surface, evidence)
    }
}

fn sampled_chart_loop_polygon(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    lp: &crate::topology::Loop,
    boundary: &FaceBoundary<'_>,
) -> Result<Option<Vec<[f64; 2]>>, cadmpeg_core::CodecError> {
    let mut polygon = Vec::new();
    for half_edge in lp.half_edges() {
        let (Some(ends), Some(candidates)) = (
            boundary.ends(*half_edge),
            boundary
                .native_pcurves
                .get(&(half_edge.curve_id, boundary.face_id)),
        ) else {
            return Ok(None);
        };
        let Some(oriented) =
            unique_oriented_native_pcurve(ctx, boundary.surface, candidates, ends)?
        else {
            return Ok(None);
        };
        let mut path = None;
        for pcurve in boundary.chart_paths.of(half_edge.curve_id) {
            for (index, &pcurve_face) in pcurve.faces.iter().enumerate() {
                if pcurve_face != boundary.face_id {
                    continue;
                }
                let points: Vec<[f64; 2]> =
                    pcurve.samples.iter().map(|sample| sample[index]).collect();
                let (Some(first), Some(last)) = (points.first(), points.last()) else {
                    continue;
                };
                if parameter_points_agree(*first, oriented.endpoints[0])
                    && parameter_points_agree(*last, oriented.endpoints[1])
                {
                    path = Some(points);
                } else if parameter_points_agree(*first, oriented.endpoints[1])
                    && parameter_points_agree(*last, oriented.endpoints[0])
                {
                    path = Some(points.into_iter().rev().collect());
                }
                if path.is_some() {
                    break;
                }
            }
            if path.is_some() {
                break;
            }
        }
        match path {
            Some(points) => {
                if points.len() > 1 {
                    let Some((_, rest)) = points.split_last() else {
                        continue;
                    };
                    polygon.extend_from_slice(rest);
                }
            }
            None => {
                boundary.push_edge(ctx, *half_edge, ends, &mut polygon, oriented.endpoints[0])?;
            }
        }
    }
    Ok(valid_parameter_polygon(&polygon).then_some(polygon))
}

fn surface_periods(surface: &SurfaceGeometry) -> [Option<f64>; 2] {
    surface
        .solved()
        .map_or([None; 2], SolvedSurfaceGeometry::parameter_periods)
}

fn geometry_chart_point(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &SurfaceGeometry,
    point: [f64; 3],
) -> Result<Option<[f64; 2]>, cadmpeg_core::CodecError> {
    let Some(parameters) =
        cadmpeg_ir::eval::analytic_surface_parameters(surface, Point3::from(point))
    else {
        return Ok(None);
    };
    let parameters = parameters.get();
    let (u, v) = (parameters.u, parameters.v);
    if !u.is_finite() || !v.is_finite() {
        return Ok(None);
    }
    let Some(projected) =
        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::surface_point(ctx, surface, u, v),
        )?)?
    else {
        return Ok(None);
    };
    let projected = projected.get();
    let scale = point
        .into_iter()
        .chain([projected.x, projected.y, projected.z])
        .map(f64::abs)
        .fold(1.0_f64, f64::max);
    let residual = [
        point[0] - projected.x,
        point[1] - projected.y,
        point[2] - projected.z,
    ];
    if crate::vecmath::dot(residual, residual).sqrt() > EPS_GEOMETRY_CHART_AGREE * scale {
        return Ok(None);
    }
    Ok(Some([u, v]))
}

fn oriented_chart_curve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    curve: &Curve,
    geometry: &CurveGeometry,
    points: [[f64; 3]; 2],
) -> Result<Option<(CurveGeometry, [f64; 2])>, cadmpeg_core::CodecError> {
    let mut oriented = geometry.clone();
    let range = match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_)) => {
            orient_line_edge_carrier(&mut oriented, points)
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
            if nurbs.periodic() {
                None
            } else {
                orient_nonperiodic_nurbs_edge_carrier(ctx, &mut oriented, points)?
            }
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)) => {
            let Some(range) = curve.parameter_range else {
                return Ok(None);
            };
            orient_periodic_conic_edge_carrier(ctx, &mut oriented, range.endpoints(), points)?
        }
        CurveGeometry::Solved(
            SolvedCurveGeometry::Parabola(_) | SolvedCurveGeometry::Hyperbola(_),
        ) => orient_nonperiodic_conic_edge_carrier(&mut oriented, points),
        _ => None,
    };
    Ok(range.map(|range| (oriented, range)))
}

fn push_unwrapped_chart_point(
    surface: &SurfaceGeometry,
    polygon: &mut Vec<[f64; 2]>,
    mut point: [f64; 2],
) {
    if let Some(previous) = polygon.last() {
        let periods = surface_periods(surface);
        point =
            std::array::from_fn(|axis| nearest_lift(point[axis], previous[axis], periods[axis]));
    }
    polygon.push(point);
}

fn geometry_sampled_chart_loop_polygon(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    lp: &crate::topology::Loop,
    boundary: &FaceBoundary<'_>,
) -> Result<Option<Vec<[f64; 2]>>, cadmpeg_core::CodecError> {
    let surface = boundary.surface;
    if !matches!(surface, SurfaceGeometry::Solved(_)) {
        return Ok(None);
    }
    let mut polygon = Vec::new();
    for half_edge in lp.half_edges() {
        let (Some(ends), Some(curve)) = (
            boundary.ends(*half_edge),
            boundary.curves.model_curve(half_edge.curve_id),
        ) else {
            return Ok(None);
        };
        let Some(interior) = boundary.interior_points(ctx, curve, ends)? else {
            return Ok(None);
        };
        let start = polygon.is_empty().then_some(ends[0]);
        for point in start.into_iter().chain(interior).chain([ends[1]]) {
            let Some(chart) = geometry_chart_point(ctx, surface, point)? else {
                return Ok(None);
            };
            push_unwrapped_chart_point(surface, &mut polygon, chart);
        }
    }
    let tolerance = EPS_GEOMETRY_CHART_AGREE;
    if let [first, .., last] = polygon.as_slice() {
        let closes = (0..2).all(|axis| {
            (last[axis] - first[axis]).abs()
                <= tolerance * first[axis].abs().max(last[axis].abs()).max(1.0)
        });
        if closes {
            polygon.pop();
        }
    }
    if polygon.is_empty() {
        return Ok(None);
    }
    let [lower, upper] = cadmpeg_ir::numeric::planar::bounds(&polygon);
    for (axis, period) in surface_periods(surface).into_iter().enumerate() {
        let Some(period) = period else {
            continue;
        };
        if upper[axis] - lower[axis] > period + tolerance {
            return Ok(None);
        }
        let shift = -(lower[axis] / period).floor() * period;
        for point in &mut polygon {
            point[axis] += shift;
        }
    }
    Ok(valid_parameter_polygon(&polygon).then_some(polygon))
}

fn ordered_sampled_chart_face_loops<'a>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    loops: &[&'a crate::topology::Loop],
    boundary: &FaceBoundary<'_>,
) -> Result<Option<Vec<&'a crate::topology::Loop>>, cadmpeg_core::CodecError> {
    let mut polygons = Vec::new();
    polygons
        .try_reserve_exact(loops.len())
        .map_err(|_| cadmpeg_core::CodecError::malformed("brep loop polygon allocation failed"))?;
    for lp in loops {
        let polygon = match sampled_chart_loop_polygon(ctx, lp, boundary)? {
            Some(polygon) => Some(polygon),
            None => geometry_sampled_chart_loop_polygon(ctx, lp, boundary)?,
        };
        let Some(polygon) = polygon else {
            return Ok(None);
        };
        polygons.push(polygon);
    }
    place_on_containing_turn(&mut polygons, surface_periods(boundary.surface));
    Ok(ordered_parameter_face_loops(loops.to_vec(), &polygons))
}

fn ordered_chart_polygon_hole_loops<'a>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    loops: &[&'a crate::topology::Loop],
    boundary: &FaceBoundary<'_>,
) -> Result<Option<Vec<&'a crate::topology::Loop>>, cadmpeg_core::CodecError> {
    let mut polygons = Vec::new();
    let mut circle_loops = Vec::new();
    for (index, lp) in loops.iter().enumerate() {
        if lp.half_edges().len() != 2 {
            let polygon = boundary
                .projected_ring(lp)
                .map(|ring| ring.polygon)
                .filter(|polygon| valid_parameter_polygon(polygon));
            let Some(polygon) = polygon else {
                return Ok(None);
            };
            polygons.push((index, polygon));
            continue;
        }
        let Some(NativeParameterLoopPolygon { polygon, .. }) =
            native_parameter_loop_polygon(ctx, lp, boundary)?
        else {
            return Ok(None);
        };
        let Some(circle) =
            proved_circle_loop_parameters(lp, &polygon, boundary.surface, boundary.curves)
        else {
            return Ok(None);
        };
        circle_loops.push((index, circle));
    }
    if circle_loops.is_empty() {
        return Ok(None);
    }
    let circles: Vec<_> = circle_loops.iter().map(|(_, circle)| *circle).collect();
    let circle_scale = circles
        .iter()
        .map(|(center, radius)| radius.max(1.0).max(center[0].abs()).max(center[1].abs()))
        .fold(1.0_f64, f64::max);
    let tolerance = EPS_GEOMETRY_AGREE * circle_scale;
    let circle_contains_circle = |outer: ([f64; 2], f64), inner: ([f64; 2], f64)| {
        let distance = (outer.0[0] - inner.0[0]).hypot(outer.0[1] - inner.0[1]);
        distance.is_finite()
            && inner.1.is_finite()
            && outer.1.is_finite()
            && distance + inner.1 + tolerance < outer.1
    };
    let circle_contains_polygon = |outer: ([f64; 2], f64), polygon: &[[f64; 2]]| {
        polygon.len() >= 3
            && polygon.iter().flatten().all(|value| value.is_finite())
            && polygon.iter().all(|point| {
                let distance = (point[0] - outer.0[0]).hypot(point[1] - outer.0[1]);
                distance.is_finite() && distance + tolerance < outer.1
            })
    };
    let circles_are_disjoint = |indices: &[usize]| {
        indices.iter().enumerate().all(|(position, first)| {
            let (center, radius) = circles[*first];
            position.checked_add(1).is_some_and(|next| {
                indices.iter().skip(next).all(|second| {
                    let (other_center, other_radius) = circles[*second];
                    (center[0] - other_center[0]).hypot(center[1] - other_center[1])
                        > radius + other_radius + tolerance
                })
            })
        })
    };
    let mut outer_candidates = Vec::new();
    for (index, polygon) in &polygons {
        let contains_polygons = polygons.iter().all(|(other, inner)| {
            other == index || polygon_strictly_contains_polygon(polygon, inner)
        });
        if contains_polygons
            && crate::decode::sweep::revolution_cap::polygon_contains_circles(polygon, &circles)
        {
            outer_candidates.push(*index);
        }
    }
    for (position, (index, circle)) in circle_loops.iter().enumerate() {
        let contains_polygons = polygons
            .iter()
            .all(|(_, polygon)| circle_contains_polygon(*circle, polygon));
        let contains_circles = circle_loops.iter().enumerate().all(|(other, (_, inner))| {
            other == position || circle_contains_circle(*circle, *inner)
        });
        let holes_are_disjoint = circles_are_disjoint(
            &(0..circle_loops.len())
                .filter(|other| *other != position)
                .collect::<Vec<_>>(),
        );
        if contains_polygons && contains_circles && holes_are_disjoint {
            outer_candidates.push(*index);
        }
    }
    let Some(outer) = exactly_one(outer_candidates.into_iter()) else {
        return Ok(None);
    };
    Ok(Some(outer_loop_first(loops, outer)))
}

fn ordered_polygon_circle_loops<'a>(
    loops: &[&'a crate::topology::Loop],
    polygons: &[Vec<[f64; 2]>],
    surface: &SurfaceGeometry,
    evidence: NativeCurveEvidence<'_>,
) -> Option<Vec<&'a crate::topology::Loop>> {
    (loops.len() >= 2 && loops.len() == polygons.len()).then_some(())?;
    let outer = exactly_one(
        polygons
            .iter()
            .enumerate()
            .filter_map(|(index, polygon)| (polygon.len() >= 3).then_some(index)),
    )?;
    for half_edge in loops[outer].half_edges() {
        let curve = evidence.model_curve(half_edge.curve_id)?;
        matches!(
            evidence.source_carriers.curve_geometry(curve),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
        )
        .then_some(())?;
    }
    let mut circles = Vec::new();
    for (index, lp) in loops.iter().enumerate() {
        if index != outer {
            circles.push(proved_circle_loop_parameters(
                lp,
                &polygons[index],
                surface,
                evidence,
            )?);
        }
    }
    crate::decode::sweep::revolution_cap::convex_polygon_contains_circles(
        &polygons[outer],
        &circles,
    )
    .then_some(())?;
    Some(outer_loop_first(loops, outer))
}

fn bounded_planar_circle_loop_parameters(
    lp: &crate::topology::Loop,
    polygon: &[[f64; 2]],
    surface: &SurfaceGeometry,
    evidence: NativeCurveEvidence<'_>,
) -> Option<([f64; 2], f64)> {
    let [first_endpoint, second_endpoint] = polygon else {
        return None;
    };
    let mut midpoints = [Vector3::new(0.0, 0.0, 0.0); 2];
    for (midpoint, half_edge) in midpoints.iter_mut().zip(lp.half_edges()) {
        let curve = evidence.model_curve(half_edge.curve_id)?;
        let [start, end] = curve.parameter_range?.endpoints();
        scalar_values_agree((end - start).abs(), std::f64::consts::PI).then_some(())?;
        let CurveGeometry::Solved(SolvedCurveGeometry::Circle(carrier)) =
            evidence.source_carriers.curve_geometry(curve)
        else {
            return None;
        };
        let reference = carrier.frame().reference().as_raw();
        let second = carrier.frame().axis().as_raw().cross(*reference);
        let radial = |angle: f64| {
            let cos = angle.cos();
            let sin = angle.sin();
            Vector3::new(
                reference.x * cos + second.x * sin,
                reference.y * cos + second.y * sin,
                reference.z * cos + second.z * sin,
            )
        };
        let [Some(first), Some(last)] = [start, end].map(|angle| {
            let point = carrier
                .center()
                .get()
                .translated(radial(angle), carrier.radius().get());
            let uv = cadmpeg_ir::eval::analytic_surface_parameters(surface, point)?.get();
            Some([uv.u, uv.v])
        }) else {
            return None;
        };
        ((parameter_points_agree(first, *first_endpoint)
            && parameter_points_agree(last, *second_endpoint))
            || (parameter_points_agree(first, *second_endpoint)
                && parameter_points_agree(last, *first_endpoint)))
        .then_some(())?;
        *midpoint = radial(start.midpoint(end));
    }
    scalar_values_agree(midpoints[0].dot(midpoints[1]), -1.0).then_some(())?;
    planar_circle_loop_parameters(lp, polygon, surface, evidence)
}

fn projected_circle_loop_polygon(
    lp: &crate::topology::Loop,
    boundary: &FaceBoundary<'_>,
) -> Option<Vec<[f64; 2]>> {
    (lp.half_edges().len() == 2).then_some(())?;
    let polygon = boundary.projected_ring(lp)?.polygon;
    bounded_planar_circle_loop_parameters(lp, &polygon, boundary.surface, boundary.curves)?;
    for (index, edge) in lp.half_edges().iter().enumerate() {
        if let Some(candidates) = boundary
            .native_pcurves
            .get(&(edge.curve_id, boundary.face_id))
        {
            let start = polygon[index];
            let next = index.checked_add(1)?;
            let end = polygon[if next == polygon.len() { 0 } else { next }];
            candidates
                .iter()
                .any(|(endpoints, _)| {
                    (parameter_points_agree(endpoints[0], start)
                        && parameter_points_agree(endpoints[1], end))
                        || (parameter_points_agree(endpoints[1], start)
                            && parameter_points_agree(endpoints[0], end))
                })
                .then_some(())?;
        }
    }
    Some(polygon)
}

struct ProvedChordArcLoop {
    inscribed: Vec<[f64; 2]>,
    circumscribed: Vec<[f64; 2]>,
}

fn proved_chord_arc_loop(
    lp: &crate::topology::Loop,
    surface: &SurfaceGeometry,
    pcurve_segments: Option<&[[[f64; 2]; 2]]>,
    world: &[[[f64; 3]; 2]],
    evidence: NativeCurveEvidence<'_>,
) -> Option<ProvedChordArcLoop> {
    let [first_edge, second_edge] = lp.half_edges() else {
        return None;
    };
    if world.len() != 2
        || world
            .iter()
            .flatten()
            .flatten()
            .any(|value| !value.is_finite())
        || first_edge.curve_id == second_edge.curve_id
    {
        return None;
    }
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = surface else {
        return None;
    };
    let first_curve = evidence.model_curve(first_edge.curve_id)?;
    let second_curve = evidence.model_curve(second_edge.curve_id)?;
    let first_geometry = evidence.source_carriers.curve_geometry(first_curve);
    let second_geometry = evidence.source_carriers.curve_geometry(second_curve);
    let (circle_index, circle, line_index, line) = match (first_geometry, second_geometry) {
        (
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
        ) => (0, circle, 1, line),
        (
            CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
        ) => (1, circle, 0, line),
        _ => return None,
    };
    let origin = plane.origin().get();
    let normal = plane.frame().axis().as_raw();
    let normal_length = normal.norm();
    if !normal_length.is_finite() || normal_length <= 0.0 {
        return None;
    }
    let mut world_uv = [[[0.0; 2]; 2]; 2];
    for (edge_index, segment) in world.iter().enumerate() {
        for (end_index, point) in segment.iter().enumerate() {
            let point = Point3::from(*point);
            let delta = point.vector_from(origin);
            let scale = delta.norm().max(1.0);
            if delta.dot(*normal).abs() > EPS_GEOMETRY_AGREE * scale * normal_length {
                return None;
            }
            let projected = cadmpeg_ir::eval::analytic_surface_parameters(surface, point)?.get();
            world_uv[edge_index][end_index] = [projected.u, projected.v];
        }
    }
    if !parameter_points_agree(world_uv[0][1], world_uv[1][0])
        || !parameter_points_agree(world_uv[1][1], world_uv[0][0])
    {
        return None;
    }
    if let Some(segments) = pcurve_segments {
        if segments.len() != 2
            || segments
                .iter()
                .flatten()
                .flatten()
                .any(|value| !value.is_finite())
            || !parameter_points_agree(segments[0][1], segments[1][0])
            || !parameter_points_agree(segments[1][1], segments[0][0])
        {
            return None;
        }
        for edge_index in 0..2 {
            for end_index in 0..2 {
                if !parameter_points_agree(
                    segments[edge_index][end_index],
                    world_uv[edge_index][end_index],
                ) {
                    return None;
                }
            }
        }
    }
    let center = circle.center().get();
    let axis = *circle.frame().axis().as_raw();
    let radius = circle.radius().get();
    if !radius.is_finite() || radius <= 0.0 || !vectors_are_parallel(axis, *normal) {
        return None;
    }
    let center_scale = radius
        .max(1.0)
        .max(center.x.abs())
        .max(center.y.abs())
        .max(center.z.abs());
    if center.vector_from(origin).dot(*normal).abs()
        > EPS_GEOMETRY_AGREE * normal_length * center_scale
    {
        return None;
    }
    let circle_curve = evidence.model_curve(lp.half_edges()[circle_index].curve_id)?;
    let [start_angle, end_angle] = circle_curve.parameter_range?.endpoints();
    let span = end_angle - start_angle;
    if !span.is_finite()
        || span <= EPS_PARAMETER_AGREE
        || span >= std::f64::consts::TAU - EPS_PARAMETER_AGREE
    {
        return None;
    }
    let reference = circle.frame().reference().as_raw();
    let transverse = axis.cross(*reference);
    let project_angle = |angle: f64| -> Option<[f64; 2]> {
        let cos = angle.cos();
        let sin = angle.sin();
        let radial = Vector3::new(
            reference.x * cos + transverse.x * sin,
            reference.y * cos + transverse.y * sin,
            reference.z * cos + transverse.z * sin,
        );
        let point = center.translated(radial, radius);
        let uv = cadmpeg_ir::eval::analytic_surface_parameters(surface, point)?.get();
        Some([uv.u, uv.v])
    };
    let arc_start = project_angle(start_angle)?;
    let arc_end = project_angle(end_angle)?;
    let circle_segment = world_uv[circle_index];
    let (traversal_start, traversal_end) = if parameter_points_agree(arc_start, circle_segment[0])
        && parameter_points_agree(arc_end, circle_segment[1])
    {
        (start_angle, end_angle)
    } else if parameter_points_agree(arc_end, circle_segment[0])
        && parameter_points_agree(arc_start, circle_segment[1])
    {
        (end_angle, start_angle)
    } else {
        return None;
    };
    if parameter_points_agree(circle_segment[0], circle_segment[1])
        || parameter_points_agree(world_uv[line_index][0], world_uv[line_index][1])
    {
        return None;
    }
    let line_origin = line.origin().get();
    let line_direction = *line.direction().as_raw();
    let line_direction_length = line_direction.norm();
    if !line_direction_length.is_finite()
        || line_direction_length <= 0.0
        || line_direction.dot(*normal).abs()
            > EPS_GEOMETRY_AGREE * normal_length * line_direction_length
    {
        return None;
    }
    for point in world[line_index] {
        let point = Point3::from(point);
        let delta = point.vector_from(line_origin);
        if delta.cross(line_direction).norm()
            > EPS_GEOMETRY_AGREE * delta.norm().max(1.0) * line_direction_length
        {
            return None;
        }
    }
    let circle_points = (0..CHORD_ARC_SAMPLE_COUNT)
        .map(|index| {
            let fraction = f64::from(index) / f64::from(CHORD_ARC_SAMPLE_COUNT);
            project_angle(traversal_start + fraction * (traversal_end - traversal_start))
        })
        .collect::<Option<Vec<_>>>()?;
    let line_point = world_uv[line_index][0];
    let inscribed_cap = circle_points.len().checked_add(1)?;
    let mut inscribed = Vec::new();
    inscribed.try_reserve_exact(inscribed_cap).ok()?;
    if circle_index == 0 {
        inscribed.extend(circle_points);
        inscribed.push(line_point);
    } else {
        inscribed.push(line_point);
        inscribed.extend(circle_points);
    }
    let tangent_points = (0..CHORD_ARC_SAMPLE_COUNT)
        .map(|index| {
            let step = span / f64::from(CHORD_ARC_SAMPLE_COUNT);
            let middle = start_angle + (f64::from(index) + 0.5) * step;
            let cos = middle.cos();
            let sin = middle.sin();
            let radial = Vector3::new(
                reference.x * cos + transverse.x * sin,
                reference.y * cos + transverse.y * sin,
                reference.z * cos + transverse.z * sin,
            );
            let point = center.translated(radial, radius / (step / 2.0).cos());
            let uv = cadmpeg_ir::eval::analytic_surface_parameters(surface, point)?.get();
            Some([uv.u, uv.v])
        })
        .collect::<Option<Vec<_>>>()?;
    let circumscribed_cap = tangent_points.len().checked_add(2)?;
    let mut circumscribed = Vec::new();
    circumscribed.try_reserve_exact(circumscribed_cap).ok()?;
    circumscribed.push(arc_start);
    circumscribed.extend(tangent_points);
    circumscribed.push(arc_end);
    Some(ProvedChordArcLoop {
        inscribed,
        circumscribed,
    })
}

struct NativeParameterLoopPolygon {
    polygon: Vec<[f64; 2]>,
    conservative: Option<Vec<[f64; 2]>>,
}

/// The polygon of a loop from the stored pcurves of its edges, or from the full
/// circle that its two arcs close on the plane of the face.
fn native_parameter_loop_polygon(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    lp: &crate::topology::Loop,
    boundary: &FaceBoundary<'_>,
) -> Result<Option<NativeParameterLoopPolygon>, cadmpeg_core::CodecError> {
    let stored = stored_parameter_loop_polygon(ctx, lp, boundary)?;
    Ok(stored.or_else(|| {
        Some(NativeParameterLoopPolygon {
            polygon: projected_circle_loop_polygon(lp, boundary)?,
            conservative: None,
        })
    }))
}

fn stored_parameter_loop_polygon(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    lp: &crate::topology::Loop,
    boundary: &FaceBoundary<'_>,
) -> Result<Option<NativeParameterLoopPolygon>, cadmpeg_core::CodecError> {
    let mut segments = Vec::new();
    let mut world_segments = Vec::new();
    let mut all_pcurves = true;
    for half_edge in lp.half_edges() {
        let Some(ends) = boundary.ends(*half_edge) else {
            return Ok(None);
        };
        world_segments.push(ends);
        let Some(candidates) = boundary
            .native_pcurves
            .get(&(half_edge.curve_id, boundary.face_id))
        else {
            all_pcurves = false;
            continue;
        };
        let Some(oriented) =
            unique_oriented_native_pcurve(ctx, boundary.surface, candidates, ends)?
        else {
            return Ok(None);
        };
        segments.push(oriented.endpoints);
    }
    if !all_pcurves && lp.half_edges().len() != 2 {
        return Ok(None);
    }
    if lp.half_edges().len() == 2 {
        let pcurve_segments = (all_pcurves && segments.len() == 2).then_some(segments.as_slice());
        if let Some(chord_arc) = proved_chord_arc_loop(
            lp,
            boundary.surface,
            pcurve_segments,
            &world_segments,
            boundary.curves,
        ) {
            return Ok(Some(NativeParameterLoopPolygon {
                polygon: chord_arc.inscribed,
                conservative: Some(chord_arc.circumscribed),
            }));
        }
    }
    if segments.len() < 3
        && (segments.len() != 2
            || lp.half_edges()[0].curve_id == lp.half_edges()[1].curve_id
            || lp.half_edges().iter().any(|half_edge| {
                boundary
                    .curves
                    .typed_nonlinear(half_edge.curve_id)
                    .is_none()
            })
            || segments
                .iter()
                .any(|segment| parameter_points_agree(segment[0], segment[1])))
        || segments
            .iter()
            .flatten()
            .flatten()
            .any(|value| !value.is_finite())
        || segments
            .iter()
            .zip(segments.iter().cycle().skip(1))
            .any(|(segment, next)| !parameter_points_agree(segment[1], next[0]))
    {
        return Ok(None);
    }
    let mut polygon = Vec::new();
    if segments.len() == 2 {
        polygon.extend(segments.iter().map(|segment| segment[0]));
    } else {
        for ((half_edge, segment), ends) in lp.half_edges().iter().zip(segments).zip(world_segments)
        {
            boundary.push_edge(ctx, *half_edge, ends, &mut polygon, segment[0])?;
        }
    }
    Ok(Some(NativeParameterLoopPolygon {
        polygon,
        conservative: None,
    }))
}

fn ordered_parameter_loops_with_bounds<'a>(
    loops: &[&'a crate::topology::Loop],
    polygons: &[Vec<[f64; 2]>],
    conservative: &[Option<Vec<[f64; 2]>>],
) -> Option<Vec<&'a crate::topology::Loop>> {
    if loops.len() == 1 {
        return Some(loops.to_vec());
    }
    if loops.len() < 2 || loops.len() != polygons.len() || loops.len() != conservative.len() {
        return None;
    }
    let outer_bounds: Vec<_> = polygons
        .iter()
        .zip(conservative)
        .map(|(polygon, conservative)| conservative.as_ref().unwrap_or(polygon))
        .collect();
    if polygons
        .iter()
        .zip(&outer_bounds)
        .any(|(inner, outer)| !valid_parameter_polygon(inner) || !valid_parameter_polygon(outer))
    {
        return None;
    }
    let outer = enclosing_loop(loops.len(), |outer, inner| {
        polygon_strictly_contains_polygon(&polygons[outer], outer_bounds[inner])
    })?;
    Some(outer_loop_first(loops, outer))
}

fn sampled_two_edge_loop_polygon(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    lp: &crate::topology::Loop,
    boundary: &FaceBoundary<'_>,
    endpoints: &[[f64; 2]],
) -> Result<Option<Vec<[f64; 2]>>, cadmpeg_core::CodecError> {
    if lp.half_edges().len() != 2 || endpoints.len() != 2 {
        return Ok(None);
    }
    let mut polygon = Vec::new();
    for (half_edge, start) in lp.half_edges().iter().zip(endpoints) {
        let Some(ends) = boundary.ends(*half_edge) else {
            return Ok(None);
        };
        let Some(curve) = boundary.curves.typed_nonlinear(half_edge.curve_id) else {
            push_unwrapped_chart_point(boundary.surface, &mut polygon, *start);
            continue;
        };
        let Some(interior) = boundary.interior_points(ctx, curve, ends)? else {
            return Ok(None);
        };
        push_unwrapped_chart_point(boundary.surface, &mut polygon, *start);
        for point in interior {
            let Some(chart) = geometry_chart_point(ctx, boundary.surface, point)? else {
                return Ok(None);
            };
            push_unwrapped_chart_point(boundary.surface, &mut polygon, chart);
        }
    }
    Ok((polygon.len() >= 3).then_some(polygon))
}

fn disjoint_native_parameter_regions<'a>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    loops: &[&'a crate::topology::Loop],
    boundary: &FaceBoundary<'_>,
) -> Result<Option<Vec<Vec<&'a crate::topology::Loop>>>, cadmpeg_core::CodecError> {
    if loops.len() < 2 {
        return Ok(None);
    }
    let mut polygons = Vec::new();
    polygons
        .try_reserve_exact(loops.len())
        .map_err(|_| cadmpeg_core::CodecError::malformed("brep loop polygon allocation failed"))?;
    for lp in loops {
        let polygon = match native_parameter_loop_polygon(ctx, lp, boundary)? {
            Some(stored) if stored.polygon.len() == 2 && stored.conservative.is_none() => {
                sampled_two_edge_loop_polygon(ctx, lp, boundary, &stored.polygon)?
            }
            Some(stored) => Some(stored.polygon),
            None => geometry_sampled_chart_loop_polygon(ctx, lp, boundary)?,
        };
        let Some(polygon) = polygon
            .filter(|polygon| valid_parameter_polygon(polygon) && regions::simple_polygon(polygon))
        else {
            return Ok(None);
        };
        polygons.push(polygon);
    }
    let periods = surface_periods(boundary.surface);
    place_on_containing_turn(&mut polygons, periods);
    let boxes: Vec<_> = polygons
        .iter()
        .map(|polygon| cadmpeg_ir::numeric::planar::bounds(polygon))
        .collect();
    let all_apart = |turns: &[[f64; 2]]| {
        boxes.iter().enumerate().all(|(index, first)| {
            index.checked_add(1).is_some_and(|next| {
                boxes
                    .iter()
                    .skip(next)
                    .all(|second| regions::boxes_apart(first, second, turns))
            })
        })
    };
    let [u_turns, v_turns] =
        periods.map(|period| period.map_or(vec![0.0], |period| vec![0.0, -period, period]));
    let turns: Vec<_> = u_turns
        .iter()
        .flat_map(|u| v_turns.iter().map(|v| [*u, *v]))
        .collect();
    let goes_around = boxes.iter().any(|[lower, upper]| {
        (0..2).any(|axis| {
            periods[axis]
                .is_some_and(|period| upper[axis] - lower[axis] >= period - EPS_GEOMETRY_AGREE)
        })
    });
    let groups = if all_apart(&turns) {
        Some((0..loops.len()).map(|index| vec![index]).collect())
    } else if goes_around || !all_apart(&turns[1..]) {
        None
    } else {
        regions::group_polygons(&polygons, regions::PolygonGroupMode::MultiRegion)
    };
    Ok(groups.map(|groups: Vec<Vec<usize>>| {
        let mut groups: Vec<Vec<_>> = groups
            .into_iter()
            .map(|group| group.into_iter().map(|index| loops[index]).collect())
            .collect();
        groups.sort_by_key(|group| group[0].half_edges()[0]);
        groups
    }))
}

fn ordered_native_parameter_face_loops<'a>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    loops: &[&'a crate::topology::Loop],
    boundary: &FaceBoundary<'_>,
) -> Result<Option<Vec<&'a crate::topology::Loop>>, cadmpeg_core::CodecError> {
    let mut polygons = Vec::new();
    let mut conservative = Vec::new();
    for lp in loops {
        let Some(polygon) = native_parameter_loop_polygon(ctx, lp, boundary)? else {
            return Ok(None);
        };
        polygons.push(polygon.polygon);
        conservative.push(polygon.conservative);
    }
    if conservative.iter().any(Option::is_some) {
        return Ok(ordered_parameter_loops_with_bounds(
            loops,
            &polygons,
            &conservative,
        ));
    }
    let (surface, curves) = (boundary.surface, boundary.curves);
    place_on_containing_turn(&mut polygons, surface_periods(surface));
    Ok(ordered_parameter_face_loops(loops.to_vec(), &polygons)
        .or_else(|| ordered_two_edge_circle_loops(loops, &polygons, surface, curves))
        .or_else(|| ordered_polygon_circle_loops(loops, &polygons, surface, curves)))
}

/// Whether an edge of a cylinder intersection keeps the path selected before its
/// polar projection. A projection that crosses the negative chart branch yields
/// only to a stored chart path that was admitted.
fn stored_path_replaces_polar(stored: Option<&str>, polar: Option<&PcurveGeometry>) -> bool {
    let Some(polar) = polar else {
        return true;
    };
    stored == Some("sampled_chart_pcurve")
        && matches!(
            polar,
            PcurveGeometry::PolarNurbs { nurbs }
                if nurbs.poles().into_iter().any(|pole| {
                    let radial = pole.radial.get();
                    let scale = radial.u.abs().max(radial.v.abs()).max(1.0);
                    radial.v < -POLAR_NEGATIVE_RADIAL_LIMIT * scale
                })
        )
}

#[cfg(test)]
mod tests;

fn push_native_pcurve_candidate(
    candidates: &mut NativePcurveCandidates,
    curve_id: u32,
    face_id: u32,
    endpoints: [[f64; 2]; 2],
    offset: usize,
) {
    let key = (curve_id, face_id);
    let values = match candidates.entry(key) {
        std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
        std::collections::btree_map::Entry::Vacant(entry) => entry.insert(Vec::new()),
    };
    values.push((endpoints, offset));
}

struct BrepSourceIndexes<'a> {
    planes: BTreeMap<u32, PlaneEquation>,
    half_edges: BTreeMap<HalfEdgeId, &'a crate::topology::HalfEdge>,
    incidence: BTreeMap<HalfEdgeId, &'a crate::topology::HalfEdgeVertexIncidence>,
}

impl<'a> BrepSourceIndexes<'a> {
    fn from_scan(carriers: &BTreeMap<u32, CarrierEquation>, scan: &'a ContainerScan<'_>) -> Self {
        let mut planes = BTreeMap::new();
        for (id, carrier) in carriers {
            if let CarrierEquation::Plane(plane) = carrier {
                planes.insert(*id, *plane);
            }
        }
        let mut half_edges = BTreeMap::new();
        for half_edge in &scan.topology.half_edges {
            half_edges.insert(half_edge.id, half_edge);
        }
        let mut incidence = BTreeMap::new();
        for binding in &scan.topology.half_edge_vertex_incidence {
            incidence.insert(binding.half_edge, binding);
        }
        Self {
            planes,
            half_edges,
            incidence,
        }
    }
}

struct BrepFaceCandidateIndexes<'a> {
    loops_by_face: BTreeMap<u32, Vec<&'a crate::topology::Loop>>,
    candidate_face_ids: BTreeSet<u32>,
    boundary_curve_ids: BTreeSet<u32>,
    legacy_nonvisible_face_reference_count: usize,
}

impl<'a> BrepFaceCandidateIndexes<'a> {
    fn from_scan(scan: &'a ContainerScan<'_>, namespaces: &NativeSurfaceNamespaces) -> Self {
        let mut loops_by_face = BTreeMap::<u32, Vec<&crate::topology::Loop>>::new();
        for lp in &scan.topology.loops {
            if let Some(face_id) = lp.face_id() {
                let face_key = face_id.get();
                let loops = match loops_by_face.entry(face_key) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => entry.insert(Vec::new()),
                };
                loops.push(lp);
            }
        }
        let mut topology_face_reference_ids = BTreeSet::new();
        for face_id in scan
            .topology
            .face_components
            .iter()
            .flat_map(|component| component.face_ids().iter().copied())
            .chain(loops_by_face.keys().copied())
        {
            topology_face_reference_ids.insert(face_id);
        }
        let legacy_nonvisible_face_reference_count = topology_face_reference_ids
            .iter()
            .filter(|face_id| !is_neutral_face_reference(scan, namespaces, **face_id))
            .count();
        loops_by_face.retain(|face_id, _| is_neutral_face_reference(scan, namespaces, *face_id));
        let mut candidate_face_ids = BTreeSet::new();
        for face_id in scan
            .topology
            .face_components
            .iter()
            .flat_map(|component| component.face_ids().iter().copied())
            .chain(loops_by_face.keys().copied())
            .filter(|face_id| is_neutral_face_reference(scan, namespaces, *face_id))
        {
            candidate_face_ids.insert(face_id);
        }
        let mut boundary_curve_ids = BTreeSet::new();
        for curve_id in loops_by_face
            .values()
            .flatten()
            .flat_map(|lp| lp.half_edges().iter().map(|half_edge| half_edge.curve_id))
        {
            boundary_curve_ids.insert(curve_id);
        }
        Self {
            loops_by_face,
            candidate_face_ids,
            boundary_curve_ids,
            legacy_nonvisible_face_reference_count,
        }
    }
}

struct BrepEdgeIndexes {
    edge_vertices: BTreeMap<u32, [u32; 2]>,
    model_curve_counts: BTreeMap<u32, usize>,
    admitted_edge_curves: BTreeSet<u32>,
}

impl BrepEdgeIndexes {
    fn from_rows(
        rows: &[crate::curve::CurveTopologyRow],
        native_edge_vertices: &BTreeMap<u32, [std::num::NonZeroU32; 2]>,
        solved_vertices: &BTreeMap<u32, [f64; 3]>,
        model_curves: &NumberedIdentityPositions,
    ) -> Self {
        let mut edge_vertices = BTreeMap::new();
        for row in crate::identity::uniquely_identified_rows(rows, |row| row.id) {
            let Some(vertices) = native_edge_vertices
                .get(&row.id)
                .copied()
                .map(|pair| pair.map(std::num::NonZeroU32::get))
            else {
                continue;
            };
            if vertices
                .iter()
                .all(|vertex| solved_vertices.contains_key(vertex))
            {
                edge_vertices.insert(row.id, vertices);
            }
        }
        let mut model_curve_counts = BTreeMap::new();
        let mut admitted_edge_curves = BTreeSet::new();
        for curve_id in edge_vertices.keys() {
            let count = if model_curves.unique(*curve_id).is_some() {
                1
            } else if model_curves.contains(*curve_id) {
                2
            } else {
                0
            };
            model_curve_counts.insert(*curve_id, count);
            if count <= 1 {
                admitted_edge_curves.insert(*curve_id);
            }
        }
        Self {
            edge_vertices,
            model_curve_counts,
            admitted_edge_curves,
        }
    }
}

struct BrepEligibleFaceIndexes {
    emitted_half_edges: BTreeSet<HalfEdgeId>,
    face_curves: BTreeSet<u32>,
    closed_single_edge_curves: BTreeSet<u32>,
    row_offsets: BTreeMap<u32, usize>,
    curve_faces: BTreeMap<u32, [u32; 2]>,
    eligible_face_ids: BTreeSet<u32>,
}

impl BrepEligibleFaceIndexes {
    fn from_faces(
        eligible_faces: &BTreeMap<u32, Vec<&crate::topology::Loop>>,
        topology_rows: &[crate::curve::CurveTopologyRow],
    ) -> Self {
        let mut emitted_half_edges = BTreeSet::new();
        let mut face_curves = BTreeSet::new();
        let mut multi_edge_curves = BTreeSet::new();
        for lp in eligible_faces.values().flatten() {
            let edges = lp.half_edges();
            for &edge in edges {
                emitted_half_edges.insert(edge);
                face_curves.insert(edge.curve_id);
                if edges.len() > 1 {
                    multi_edge_curves.insert(edge.curve_id);
                }
            }
        }
        let closed_single_edge_curves = face_curves
            .difference(&multi_edge_curves)
            .copied()
            .collect();
        let mut row_offsets = BTreeMap::new();
        for row in topology_rows {
            row_offsets.insert(row.id, row.offset);
        }
        let mut curve_faces = BTreeMap::new();
        for row in crate::identity::uniquely_identified_rows(topology_rows, |row| row.id) {
            curve_faces.insert(row.id, row.stored_face_ids());
        }
        let mut eligible_face_ids = BTreeSet::new();
        for face_id in eligible_faces.keys() {
            eligible_face_ids.insert(*face_id);
        }
        Self {
            emitted_half_edges,
            face_curves,
            closed_single_edge_curves,
            row_offsets,
            curve_faces,
            eligible_face_ids,
        }
    }
}

/// In the legacy ASCII layout, only a curve of an admitted face gives an edge.
fn layout_gives_edge(
    scan: &ContainerScan,
    curve_id: u32,
    curve_faces: &BTreeMap<u32, [u32; 2]>,
    eligible_face_ids: &BTreeSet<u32>,
) -> bool {
    !matches!(
        scan.framing.layout,
        crate::container::Layout::LegacyAscii(_)
    ) || curve_faces
        .get(&curve_id)
        .is_some_and(|faces| faces.iter().any(|face| eligible_face_ids.contains(face)))
}

struct BrepBodyIndexes {
    neutral_edge_curves: BTreeSet<u32>,
    body_components: Vec<NeutralShellSpec>,
}

impl BrepBodyIndexes {
    fn from_components(
        scan: &ContainerScan,
        admitted_components: &[&crate::topology::FaceComponent],
        admitted_edge_curves: &BTreeSet<u32>,
        eligible_faces: &BTreeMap<FaceRegionKey, Vec<&crate::topology::Loop>>,
        eligible_face_ids: &BTreeSet<u32>,
        curve_faces: &BTreeMap<u32, [u32; 2]>,
    ) -> Self {
        let mut neutral_edge_curves = BTreeSet::new();
        for curve_id in admitted_components
            .iter()
            .flat_map(|component| component.curve_ids().iter().copied())
            .filter(|curve_id| admitted_edge_curves.contains(curve_id))
            .filter(|curve_id| layout_gives_edge(scan, *curve_id, curve_faces, eligible_face_ids))
        {
            neutral_edge_curves.insert(curve_id);
        }
        let mut body_components = Vec::new();
        for component in admitted_components {
            let mut faces = Vec::new();
            for source in component.face_ids() {
                faces.extend(
                    eligible_faces
                        .range(FaceRegionKey::from(*source)..)
                        .take_while(|(key, _)| key.source == *source)
                        .map(|(key, _)| *key),
                );
            }
            let mut curves = BTreeSet::new();
            for curve_id in component
                .curve_ids()
                .iter()
                .copied()
                .filter(|curve_id| neutral_edge_curves.contains(curve_id))
            {
                curves.insert(curve_id);
            }
            body_components.push(NeutralShellSpec {
                faces,
                wire_curves: curves,
            });
        }
        Self {
            neutral_edge_curves,
            body_components,
        }
    }
}

fn face_region_loops<'a>(
    faces: &BTreeMap<u32, Vec<&'a crate::topology::Loop>>,
    mut face_regions: BTreeMap<u32, Vec<Vec<&'a crate::topology::Loop>>>,
) -> Result<BTreeMap<FaceRegionKey, Vec<&'a crate::topology::Loop>>, cadmpeg_core::CodecError> {
    let mut regions = BTreeMap::new();
    for (face_id, loops) in faces {
        let Some(face_regions) = face_regions.remove(face_id) else {
            regions.insert(FaceRegionKey::from(*face_id), loops.clone());
            continue;
        };
        for region in face_regions {
            let outer = region
                .first()
                .and_then(|lp| lp.half_edges().first())
                .copied()
                .ok_or_else(|| cadmpeg_core::CodecError::malformed("empty face region"))?;
            let key = FaceRegionKey {
                source: *face_id,
                outer: Some(outer),
            };
            regions.insert(key, region);
        }
    }
    Ok(regions)
}

fn used_brep_vertices(
    neutral_edge_curves: &BTreeSet<u32>,
    edge_vertices: &BTreeMap<u32, [u32; 2]>,
) -> BTreeSet<u32> {
    let mut used_vertices = BTreeSet::new();
    for vertex_id in neutral_edge_curves
        .iter()
        .filter_map(|curve_id| edge_vertices.get(curve_id))
        .flatten()
        .copied()
    {
        used_vertices.insert(vertex_id);
    }
    used_vertices
}

fn loop_id(face: FaceRegionKey, index: usize) -> Result<LoopId, cadmpeg_core::CodecError> {
    let namespace = &crate::identity::VISIBGEOM_LOOP;
    match index {
        0 => crate::identity::compose_checked(namespace, face),
        _ => crate::identity::compose_checked(namespace, format_args!("{face}:{index}")),
    }
}

fn coedge_id(half_edge: HalfEdgeId) -> Result<CoedgeId, cadmpeg_core::CodecError> {
    crate::identity::compose_checked(
        &crate::identity::VISIBGEOM_COEDGE,
        format_args!("{}:{}", half_edge.curve_id, half_edge.side.index()),
    )
}

fn pcurve_id(
    curve_id: u32,
    face_id: u32,
    piece: usize,
) -> Result<PcurveId, cadmpeg_core::CodecError> {
    let namespace = &crate::identity::VISIBGEOM_PCURVE;
    if piece == 0 {
        crate::identity::compose_checked(namespace, format_args!("{curve_id}:{face_id}"))
    } else {
        crate::identity::compose_checked(namespace, format_args!("{curve_id}:{face_id}:{piece}"))
    }
}

/// The identities of the body, the region and the shells of the component at
/// `index`.
fn component_ids(
    index: usize,
    shell_count: usize,
) -> Result<(BodyId, RegionId, Vec<ShellId>), cadmpeg_core::CodecError> {
    use crate::identity::{compose_checked, VISIBGEOM_BODY, VISIBGEOM_REGION, VISIBGEOM_SHELL};
    let number = index
        .checked_add(1)
        .ok_or_else(|| cadmpeg_core::CodecError::malformed("Creo component index overflows"))?;
    let shells = (0..shell_count)
        .map(|shell| match shell {
            0 => compose_checked(&VISIBGEOM_SHELL, number),
            _ => {
                let shell_number = shell.checked_add(1).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("Creo shell index overflows")
                })?;
                compose_checked(&VISIBGEOM_SHELL, format_args!("{number}:{shell_number}"))
            }
        })
        .collect::<Result<_, _>>()?;
    Ok((
        compose_checked(&VISIBGEOM_BODY, number)?,
        compose_checked(&VISIBGEOM_REGION, number)?,
        shells,
    ))
}

struct GatedComponents<'a, 'b> {
    namespaces: &'a NativeSurfaceNamespaces<'b>,
    body_components: &'a [NeutralShellSpec],
    eligible_regions: &'a BTreeMap<FaceRegionKey, Vec<&'b crate::topology::Loop>>,
    face_curves: &'a BTreeSet<u32>,
    neutral_edge_curves: &'a BTreeSet<u32>,
    edge_vertices: &'a BTreeMap<u32, [u32; 2]>,
    native_pcurves: &'a NativePcurveCandidates,
    scan: &'a ContainerScan<'b>,
}

impl GatedComponents<'_, '_> {
    fn face_records(&self) -> Result<BTreeMap<FaceId, Vec<Identity>>, cadmpeg_core::CodecError> {
        use crate::identity::compose_checked;
        let edge_records = |curve_id: u32| -> Result<Vec<Identity>, cadmpeg_core::CodecError> {
            if !self.neutral_edge_curves.contains(&curve_id) {
                return Ok(Vec::new());
            }
            let vis = self.scan.curves.visibility(curve_id);
            let mut records = vec![
                compose_checked(vis.curve, curve_id)?,
                compose_checked(vis.edge, curve_id)?,
            ];
            for vertex in self.edge_vertices.get(&curve_id).into_iter().flatten() {
                records.push(compose_checked(&crate::identity::VISIBGEOM_VERTEX, vertex)?);
            }
            Ok(records)
        };
        let mut face_reach = BTreeMap::<FaceId, Vec<Identity>>::new();
        let mut component_reach = Vec::new();
        for (component_index, component) in self.body_components.iter().enumerate() {
            let mut first_face = None::<FaceId>;
            for face_key in &component.faces {
                let face = compose_checked::<FaceId>(&crate::identity::VISIBGEOM_FACE, face_key)?;
                let mut records =
                    vec![Identity::from(self.namespaces.surface_id(face_key.source)?)];
                let loops = self
                    .eligible_regions
                    .get(face_key)
                    .map_or(&[][..], Vec::as_slice);
                for (loop_index, native_loop) in loops.iter().enumerate() {
                    records.push(loop_id(*face_key, loop_index)?.into());
                    for half_edge in native_loop.half_edges() {
                        records.push(coedge_id(*half_edge)?.into());
                        if self
                            .native_pcurves
                            .contains_key(&(half_edge.curve_id, face_key.source))
                        {
                            records.push(pcurve_id(half_edge.curve_id, face_key.source, 0)?.into());
                        }
                        records.extend(edge_records(half_edge.curve_id)?);
                    }
                }
                if first_face.as_ref().is_none_or(|first| face < *first) {
                    first_face = Some(face.clone());
                }
                face_reach.insert(face, records);
            }
            let topology = BrepComponentTopology::from_component(
                &component.wire_curves,
                self.face_curves,
                &component.faces,
                self.eligible_regions,
                self.edge_vertices,
            );
            let shells = split_neutral_component_shells(
                &component.faces,
                &topology.wire_curves,
                &topology.face_vertices,
                self.edge_vertices,
            );
            let (body, region, shell_ids) = component_ids(component_index, shells.len())?;
            let mut records = shells
                .iter()
                .zip(shell_ids)
                .filter(|(shell, _)| !shell.is_empty())
                .map(|(_, id)| Identity::from(id))
                .collect::<Vec<_>>();
            records.extend([region.into(), body.into()]);
            for curve_id in &topology.wire_curves {
                records.extend(edge_records(*curve_id)?);
            }
            component_reach.push((first_face, records));
        }
        let Some(first_face) = face_reach.keys().next().cloned() else {
            return Ok(BTreeMap::new());
        };
        let mut rest = Vec::new();
        for curve_id in self.neutral_edge_curves {
            rest.extend(edge_records(*curve_id)?);
        }
        let mut named = BTreeSet::<Identity>::new();
        let mut gated: BTreeMap<FaceId, Vec<Identity>> = face_reach
            .keys()
            .map(|face| (face.clone(), Vec::new()))
            .collect();
        let reached = face_reach.into_iter().chain(
            component_reach
                .into_iter()
                .map(|(first, records)| (first.unwrap_or_else(|| first_face.clone()), records)),
        );
        for (face, records) in reached.chain(std::iter::once((first_face.clone(), rest))) {
            for record in records {
                if named.insert(record.clone()) {
                    gated.entry(face.clone()).or_default().push(record);
                }
            }
        }
        Ok(gated)
    }
}

struct BrepComponentTopology {
    component_face_curves: BTreeSet<u32>,
    wire_curves: BTreeSet<u32>,
    face_vertices: BTreeMap<FaceRegionKey, BTreeSet<u32>>,
}

impl BrepComponentTopology {
    fn from_component(
        component_curves: &BTreeSet<u32>,
        face_curves: &BTreeSet<u32>,
        faces: &[FaceRegionKey],
        eligible_faces: &BTreeMap<FaceRegionKey, Vec<&crate::topology::Loop>>,
        edge_vertices: &BTreeMap<u32, [u32; 2]>,
    ) -> Self {
        let mut component_face_curves = BTreeSet::new();
        for curve_id in component_curves.intersection(face_curves) {
            component_face_curves.insert(*curve_id);
        }
        let mut wire_curves = BTreeSet::new();
        for curve_id in component_curves.difference(face_curves) {
            wire_curves.insert(*curve_id);
        }
        let mut face_vertices = BTreeMap::<_, BTreeSet<_>>::new();
        for face_id in faces {
            let vertices = face_vertices.entry(*face_id).or_default();
            for native_loop in &eligible_faces[face_id] {
                for half_edge in native_loop.half_edges() {
                    vertices.extend(edge_vertices[&half_edge.curve_id]);
                }
            }
        }
        Self {
            component_face_curves,
            wire_curves,
            face_vertices,
        }
    }
}

struct BrepShellReferences {
    edge_ids: Vec<EdgeId>,
}

impl BrepShellReferences {
    fn from_shell(
        shell: &NeutralShellSpec,
        shell_id: &ShellId,
        face_shell_ids: &mut BTreeMap<FaceRegionKey, ShellId>,
        scan: &ContainerScan,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        for face_id in &shell.faces {
            face_shell_ids.insert(
                *face_id,
                crate::identity::copy_checked_id(shell_id.as_str())?,
            );
        }
        let mut edge_ids = Vec::new();
        for curve_id in &shell.wire_curves {
            edge_ids.push(crate::identity::compose_checked::<EdgeId>(
                scan.curves.visibility(*curve_id).edge,
                *curve_id,
            )?);
        }
        Ok(Self { edge_ids })
    }
}

struct BrepFaceReferences {
    face: FaceId,
    shell_id: ShellId,
    loop_ids: Vec<LoopId>,
    face_loops: Option<cadmpeg_ir::topology::FaceLoops>,
}

impl BrepFaceReferences {
    fn from_loops(
        face_id: FaceRegionKey,
        shell_id: &ShellId,
        loop_count: usize,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        let face = crate::identity::compose_checked(&crate::identity::VISIBGEOM_FACE, face_id)?;
        let shell_id = crate::identity::copy_checked_id(shell_id.as_str())?;
        let mut loop_ids = Vec::new();
        for index in 0..loop_count {
            loop_ids.push(loop_id(face_id, index)?);
        }
        let face_loops = match loop_ids.split_first() {
            Some((outer, inner)) => {
                let outer = crate::identity::copy_checked_id(outer.as_str())?;
                let mut inner_ids = Vec::new();
                for id in inner {
                    inner_ids.push(crate::identity::copy_checked_id(id.as_str())?);
                }
                Some(cadmpeg_ir::topology::FaceLoops::classified(
                    outer, inner_ids,
                ))
            }
            None => None,
        };
        Ok(Self {
            face,
            shell_id,
            loop_ids,
            face_loops,
        })
    }
}

fn state_face_loops(
    classified: Option<cadmpeg_ir::topology::FaceLoops>,
    face: &FaceId,
    source_face: (&str, u32),
    surface: Option<&SurfaceGeometry>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> cadmpeg_ir::topology::FaceLoops {
    if let Some(loops) = classified {
        return loops;
    }
    let (loops, unstated) = cadmpeg_ir::topology::FaceLoops::unspecified_on(Vec::new(), surface);
    if let Some(kind) = unstated {
        losses.push(
            crate::loss::CreoLossCode::TopologyFaceBoundaryUnstated
                .note(format!(
                "{} face {} states no loop on a {kind}, which no face covers whole: face {} is \
                 stated partial",
                source_face.0,
                source_face.1,
                face.as_str()
            ))
                .with_entity(face.as_str()),
        );
    }
    loops
}

fn topology_boundary_sense(
    lp: &crate::topology::Loop,
    surface: &SurfaceGeometry,
    incidence: &BTreeMap<HalfEdgeId, &crate::topology::HalfEdgeVertexIncidence>,
    vertices: &BTreeMap<u32, [f64; 3]>,
    evidence: NativeCurveEvidence<'_>,
) -> Option<Sense> {
    let mut points = Vec::new();
    let mut bindings = Vec::new();
    for edge in lp.half_edges() {
        let curve = evidence.model_curve(edge.curve_id)?;
        matches!(
            evidence.source_carriers.curve_geometry(curve),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
        )
        .then_some(())?;
        let binding = incidence.get(edge)?;
        let end = binding.end_vertex_id?;
        let point = Point3::from(*vertices.get(&binding.start_vertex_id.get())?);
        let uv = cadmpeg_ir::eval::analytic_surface_parameters(surface, point)?.get();
        points.push([uv.u, uv.v]);
        bindings.push((binding.start_vertex_id, end));
    }
    bindings
        .iter()
        .zip(bindings.iter().cycle().skip(1))
        .all(|(a, b)| a.1 == b.0)
        .then_some(())?;
    crate::decode::sweep::revolution_cap::convex_polygon_contains_circles(&points, &[])
        .then_some(())?;
    let [a, b, c] = [points[0], points[1], points[2]];
    let winding = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    Some(if winding > 0.0 {
        Sense::Reversed
    } else {
        Sense::Forward
    })
}

fn native_loop_ring(
    native_loop: &crate::topology::Loop,
    face_id: u32,
) -> Result<cadmpeg_ir::topology::LoopRing, cadmpeg_core::CodecError> {
    let mut coedge_ids = Vec::new();
    for half_edge in native_loop.half_edges().iter().rev() {
        coedge_ids.push(coedge_id(*half_edge)?);
    }
    match cadmpeg_ir::topology::LoopRing::new(coedge_ids, Vec::new()) {
        Ok(ring) => Ok(ring),
        Err(error) => Err(cadmpeg_core::CodecError::malformed(format!(
            "VisibGeom face {face_id} loop ring: {error}"
        ))),
    }
}

fn native_coedge_sense(side: crate::topology::Side) -> Sense {
    match side {
        crate::topology::Side::Zero => Sense::Reversed,
        crate::topology::Side::One => Sense::Forward,
    }
}

fn push_untransferred_pcurve_loss(
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    curve_id: u32,
    face_id: u32,
    record: impl std::fmt::Display,
) {
    crate::loss::CreoLossCode::VisibGeomCurveUntransferred.push(
        losses,
        format_args!(
            "VisibGeom curve row {curve_id} on face {face_id} states no pcurve carrier: {record}"
        ),
    );
}

struct SampledEdgeCurve {
    curve: sampled_curve::SampledIntersection,
    /// The measured gap of a curve that only the stated accuracy admits.
    stated: Option<cadmpeg_ir::scalar::PositiveLength>,
}

fn widen_gap(gaps: &mut BTreeMap<u32, f64>, vertex: u32, gap: f64) {
    let widest = gaps.entry(vertex).or_default();
    *widest = widest.max(gap);
}

/// The curve of the stored samples of `path` between `points`.
///
/// Legacy persistence also states the curve by its path on one placed surface.
/// Two placed paths can agree within the accuracy that the model states.
/// `stored_reversed` is the direction of the paths that the curve row states.
fn sampled_edge_curve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    path: &crate::curve::TwoChartPcurveSamples,
    surfaces: [Option<&SurfaceGeometry>; 2],
    points: [[f64; 3]; 2],
    stored_reversed: Option<bool>,
) -> Result<Option<SampledEdgeCurve>, cadmpeg_core::CodecError> {
    let surfaces = surfaces.map(|surface| {
        surface.filter(|surface| {
            !matches!(
                surface,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
            )
        })
    });
    let curves = &scan.curves;
    let legacy = matches!(
        scan.framing.layout,
        crate::container::Layout::LegacyAscii(_)
    ) && (!curves.angular_two_chart_curve_ids.contains(&path.curve_id)
        || curves
            .legacy_compatible_angular_curve_ids
            .contains(&path.curve_id));
    if !legacy && surfaces.iter().any(Option::is_none) {
        return Ok(None);
    }
    if let Some(curve) = sampled_curve::carrier(ctx, path, surfaces, points, None, stored_reversed)?
    {
        return Ok(Some(SampledEdgeCurve {
            curve,
            stated: None,
        }));
    }
    let supported_chart = !curves.angular_two_chart_curve_ids.contains(&path.curve_id)
        || curves
            .legacy_compatible_angular_curve_ids
            .contains(&path.curve_id);
    let Some(accuracy) = scan.framing.model_accuracy.filter(|_| supported_chart) else {
        return Ok(None);
    };
    Ok(
        sampled_curve::carrier(ctx, path, surfaces, points, Some(accuracy), stored_reversed)?
            .and_then(|curve| {
                let stated = Some(cadmpeg_ir::scalar::PositiveLength::new(curve.gap)?);
                Some(SampledEdgeCurve { curve, stated })
            }),
    )
}

/// The line between `points` where a plane beside the curve states its two path
/// ends. The caller asks only for a curve without interior samples.
fn planar_endpoint_chord(
    scan: &ContainerScan,
    curve_id: u32,
    faces: [u32; 2],
    planes: &BTreeMap<u32, PlaneEquation>,
    points: [[f64; 3]; 2],
) -> Option<CurveGeometry> {
    let path = exactly_one(
        scan.curves
            .pcurves
            .iter()
            .filter(|path| path.curve_id == curve_id),
    )?;
    (path
        .faces
        .map(|face| face.map_or(0, std::num::NonZeroU32::get))
        == faces)
        .then_some(())?;
    let linear = faces
        .into_iter()
        .zip([path.face_0_endpoints, path.face_1_endpoints])
        .any(|(face, [a, b])| {
            a != b
                && planes.get(&face).is_some_and(|plane| {
                    points.into_iter().all(|point| {
                        crate::decode::analytic::planes::point_on_carrier(
                            point,
                            CarrierEquation::Plane(*plane),
                        )
                    })
                })
        });
    linear.then_some(())?;
    let [a, b] = points.map(Point3::from);
    Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(a, b.vector_from(a).unit()?).ok()?,
    )))
}

pub(in super::super) fn transfer_native_brep(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    scan: &ContainerScan,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    inputs: NativeBrepInputs<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    source_carriers: &mut crate::decode::source_carriers::SourceUnitCarriers,
) -> Result<NativeBrepTransferSummary, cadmpeg_core::CodecError> {
    let carriers = inputs.carriers.carriers(ctx, scan, ir, source_carriers)?;
    let curve_evidence = &inputs;
    let BrepSourceIndexes {
        planes,
        half_edges,
        incidence,
    } = BrepSourceIndexes::from_scan(&carriers, scan);
    let face_orientations = native_face_orientations(scan);
    let solved_vertex_result = solve_topological_vertices(
        ctx,
        scan,
        ir,
        &carriers,
        curve_evidence.nurbs_endpoints,
        source_carriers,
    )?;
    let solved_vertices = &solved_vertex_result.points;
    let chart_paths = ChartPaths::new(&scan.curves.two_chart_pcurves);
    let cap_chart_paths = ChartPaths::new(&scan.curves.cap_chart_pcurves);
    let mut native_pcurves = NativePcurveCandidates::new();
    for (curve_id, faces, face_0_endpoints, face_1_endpoints, offset) in scan
        .curves
        .pcurves
        .iter()
        .map(|pcurve| {
            let [face_0_endpoints, face_1_endpoints] = canonicalized_pcurve_endpoints(
                scan,
                pcurve.faces,
                pcurve.face_0_endpoints,
                pcurve.face_1_endpoints,
            );
            (
                pcurve.curve_id,
                pcurve.faces,
                face_0_endpoints,
                face_1_endpoints,
                pcurve.offset,
            )
        })
        .chain(scan.curves.bound_prototype_pcurves.iter().map(|pcurve| {
            let [face_0_endpoints, face_1_endpoints] = canonicalized_pcurve_endpoints(
                scan,
                pcurve.faces,
                pcurve.face_0_endpoints,
                pcurve.face_1_endpoints,
            );
            (
                pcurve.curve_id,
                pcurve.faces,
                face_0_endpoints,
                face_1_endpoints,
                pcurve.offset,
            )
        }))
    {
        for (face, endpoints) in faces.into_iter().zip([face_0_endpoints, face_1_endpoints]) {
            if let Some(face) = face {
                push_native_pcurve_candidate(
                    &mut native_pcurves,
                    curve_id,
                    face.get(),
                    endpoints,
                    offset,
                );
            }
        }
    }
    let model_surfaces =
        crate::decode::analytic::pcurves::ModelSurfaceIndex::new(&ir.geometry.surfaces);
    let unplaced_charts =
        crate::decode::analytic::pcurves::unresolved_plane_chart_ids(scan, source_carriers);
    for pcurve in &scan.curves.two_chart_pcurves {
        let Some(endpoint_sets) = crate::decode::analytic::pcurves::mapped_two_chart_endpoint_sets(
            ctx,
            scan,
            &model_surfaces,
            &unplaced_charts,
            pcurve,
            source_carriers,
        )?
        else {
            continue;
        };
        for (face_id, endpoints) in pcurve.faces.into_iter().zip(endpoint_sets.paths()) {
            if let Some(endpoints) = endpoints {
                push_native_pcurve_candidate(
                    &mut native_pcurves,
                    pcurve.curve_id,
                    face_id,
                    endpoints,
                    pcurve.offset,
                );
            }
        }
    }
    for pcurve in crate::curve::fc02_short_pcurve_endpoints(
        &scan.curves.parameters,
        &scan.curves.topology_rows,
    ) {
        let [face_0_endpoints, _] = canonicalized_pcurve_endpoints(
            scan,
            pcurve.faces.map(std::num::NonZeroU32::new),
            pcurve.face_0_endpoints,
            pcurve.face_0_endpoints,
        );
        push_native_pcurve_candidate(
            &mut native_pcurves,
            pcurve.curve_id,
            pcurve.faces[0],
            face_0_endpoints,
            pcurve.offset,
        );
    }
    native_pcurves.retain(|(_, face), _| !unplaced_charts.contains(face));
    let native_edge_vertices =
        crate::topology::edge_vertex_pairs(&scan.topology.half_edge_vertex_incidence);
    let joined_topology_rows: Vec<_> = scan.curves.joined_topology_rows().cloned().collect();
    let mut model_curves = NumberedIdentityPositions::new_with_prefixes(
        ir.geometry.curves.iter().map(|curve| curve.id.as_str()),
        &["creo:visibgeom:curve#", "creo:novisgeom:curve#"],
    );
    let BrepEdgeIndexes {
        edge_vertices,
        mut model_curve_counts,
        admitted_edge_curves,
    } = BrepEdgeIndexes::from_rows(
        &joined_topology_rows,
        &native_edge_vertices,
        solved_vertices,
        &model_curves,
    );
    let mut surface_positions = model_surfaces.into_positions();
    let namespaces = NativeSurfaceNamespaces::new(scan);
    let mut revolution_ranges = BTreeMap::new();
    let mut refused_revolution_ranges = BTreeSet::new();
    let mut proved_generators = BTreeSet::new();
    let mut proved_cylinder_intersections = BTreeSet::new();
    let mut sampled_pcurves = BTreeMap::<(u32, u32), PcurveGeometry>::new();
    let mut stated_paths = BTreeMap::new();
    let mut vertex_gaps = solved_vertex_result.spreads;
    let mut settled_paths = BTreeSet::new();
    let revolution_boundaries =
        crate::decode::sweep::revolution_carriers::RevolutionBoundaries::new(scan);
    let mut ruled_face_ids = BTreeSet::new();
    for record in &scan.surfaces.parameters {
        if record.ruled_arc_z_frame().is_none() {
            continue;
        }
        let expected = crate::identity::compose_checked::<cadmpeg_ir::ids::ProceduralSurfaceId>(
            &crate::identity::VISIBGEOM_RULED_SURFACE,
            record.surface_id,
        )?;
        let is_ruled = surface_positions
            .named(namespaces.prefix(record.surface_id), record.surface_id)
            .and_then(NamedSurfaces::unique)
            .and_then(|position| ir.geometry.surfaces.get(position))
            .and_then(|surface| {
                source_carriers
                    .surface_geometry(surface)
                    .procedural_construction()
            })
            .is_some_and(|construction| *construction == expected);
        if is_ruled {
            ruled_face_ids.insert(record.surface_id);
        }
    }
    let mut ruled_boundaries = ruled_boundaries::collect(scan, &edge_vertices, solved_vertices);
    ruled_boundaries.retain(|(_, face), _| ruled_face_ids.contains(face));
    let conflicting_ruled_curves: BTreeSet<_> = joined_topology_rows
        .iter()
        .filter_map(|row| {
            let [Some(first), Some(second)] = row.faces else {
                return None;
            };
            let first = ruled_boundaries.get(&(row.id, first.get()))?;
            let second = ruled_boundaries.get(&(row.id, second.get()))?;
            (!first.same_edge(second)).then_some(row.id)
        })
        .collect();
    ruled_boundaries.retain(|(curve, _), _| !conflicting_ruled_curves.contains(curve));
    let mut ruled_curve_ranges = BTreeMap::new();
    for row in crate::identity::uniquely_identified_rows(&joined_topology_rows, |row| row.id) {
        let Some(vertices) = edge_vertices.get(&row.id) else {
            continue;
        };
        let position = model_curves.unique(row.id);
        let points = vertices.map(|vertex| solved_vertices[&vertex]);
        let unresolved = position.map_or(model_curve_counts[&row.id] == 0, |position| {
            matches!(
                source_carriers
                    .curve_geometry(&ir.geometry.curves[position])
                    .solved(),
                Some(SolvedCurveGeometry::Unknown { .. })
            )
        });
        let ruled_boundary = row
            .faces
            .iter()
            .flatten()
            .filter_map(|face| ruled_boundaries.get(&(row.id, face.get())))
            .find(|boundary| {
                unresolved
                    || position
                        .and_then(|position| ir.geometry.curves.get(position))
                        .is_some_and(|curve| {
                            matches!(
                                boundary.geometry.solved(),
                                Some(SolvedCurveGeometry::Circle(_))
                            ) && boundary.matches_carrier(source_carriers.curve_geometry(curve))
                        })
            });
        if let Some(boundary) = ruled_boundary {
            let vis = scan.curves.visibility(row.id);
            let section_name = vis.section;
            let id = crate::identity::compose_checked::<CurveId>(vis.curve, row.id)?;
            let range = if matches!(
                boundary.geometry.solved(),
                Some(SolvedCurveGeometry::Circle(_))
            ) {
                cadmpeg_ir::scalar::IncreasingParameterInterval::new(boundary.range)
            } else {
                None
            };
            if position.is_none() {
                model_curves.admit(id.as_str(), ir.geometry.curves.len());
            }
            source_carriers.settle_row_curve(
                ctx,
                ir,
                annotations,
                position,
                (id, boundary.geometry.clone(), range),
                CarrierRecord {
                    section: section_name,
                    offset: boundary.offset,
                    tag: "ruled_surface_boundary",
                    object: format_args!("{section_name}:{}", row.id),
                },
            )?;
            ruled_curve_ranges.insert(row.id, boundary.range);
            model_curve_counts.insert(row.id, 1);
            settled_paths.insert(row.id.to_string());
            continue;
        }
        if unresolved
            && !scan.surfaces.withholds_curve_charts(row.id)
            && !scan.curves.ambiguous_two_chart_curve_ids.contains(&row.id)
        {
            let faces = row
                .faces
                .map(|face| face.map_or(0, std::num::NonZeroU32::get));
            let surfaces = faces.map(|face| {
                (!unplaced_charts.contains(&face))
                    .then(|| surface_positions.named(namespaces.prefix(face), face))
                    .flatten()
                    .and_then(NamedSurfaces::unique)
                    .map(|index| source_carriers.surface_geometry(&ir.geometry.surfaces[index]))
            });
            let samples = chart_paths.of(row.id);
            let sample = samples.first().copied();
            let ambiguous_samples = samples.len() > 1;
            let chord = if chart_paths.interior(row.id).next().is_none() {
                planar_endpoint_chord(scan, row.id, faces, &planes, points)
            } else {
                None
            };
            let candidate = if let Some(chord) = chord {
                Some((chord, "planar_pcurve_endpoint_chord"))
            } else if let [Some(first_surface), Some(second_surface)] = surfaces {
                if ambiguous_samples {
                    None
                } else if let Some(pcurve) = sample {
                    if pcurve.faces == faces {
                        if let Some(geometry) = cylinder_intersection::carrier(
                            ctx,
                            pcurve,
                            [first_surface, second_surface],
                            points,
                        )? {
                            Some((geometry, "paired_cylinder_intersection"))
                        } else {
                            fillet_intersection::carrier(
                                ctx,
                                pcurve,
                                [first_surface, second_surface],
                                points,
                            )?
                            .map(|geometry| (geometry, "fillet_nurbs_intersection"))
                        }
                    } else {
                        None
                    }
                } else {
                    let parameter = exactly_one(
                        scan.curves
                            .parameters
                            .iter()
                            .filter(|parameter| parameter.curve_id == row.id),
                    );
                    let frames = faces.map(|face| {
                        exactly_one(
                            scan.surfaces
                                .parameters
                                .iter()
                                .filter(|parameter| parameter.surface_id == face),
                        )
                        .and_then(crate::surface::SurfaceParameterRecord::positional_cylinder_frame)
                    });
                    if let (Some(_), [Some(first_frame), Some(second_frame)]) = (
                        parameter.filter(|parameter| {
                            crate::curve::record_matches_topology_row(parameter, row)
                        }),
                        frames,
                    ) {
                        cylinder_intersection::bounded::carrier(
                            [first_surface, second_surface],
                            &[first_frame, second_frame],
                            points,
                        )
                        .map(|geometry| (geometry, "bounded_cylinder_intersection"))
                    } else {
                        None
                    }
                }
            } else {
                None
            };
            let sampled = match (candidate.is_none(), sample) {
                (true, Some(pcurve)) if !ambiguous_samples && pcurve.faces == faces => {
                    sampled_edge_curve(
                        ctx,
                        scan,
                        pcurve,
                        surfaces,
                        points,
                        row.paths_run_reversed(),
                    )?
                }
                _ => None,
            };
            let admitted = candidate
                .map(|(geometry, witness)| (geometry, witness, [None, None]))
                .or_else(|| {
                    let sampled = sampled?;
                    if let Some(tolerance) = sampled.stated {
                        stated_paths.insert(row.id, tolerance);
                        for (vertex, gap) in vertices.iter().zip(sampled.curve.end_gaps) {
                            widen_gap(&mut vertex_gaps, *vertex, gap);
                        }
                    }
                    Some((
                        sampled.curve.geometry,
                        "sampled_surface_intersection",
                        sampled.curve.pcurves,
                    ))
                });
            if let Some((geometry, witness, pcurves)) = admitted {
                let vis = scan.curves.visibility(row.id);
                let section_name = vis.section;
                let id = crate::identity::compose_checked::<CurveId>(vis.curve, row.id)?;
                let end = if witness == "planar_pcurve_endpoint_chord" {
                    Point3::from(points[0]).distance(Point3::from(points[1]))
                } else {
                    1.0
                };
                if position.is_none() {
                    model_curves.admit(id.as_str(), ir.geometry.curves.len());
                }
                source_carriers.settle_row_curve(
                    ctx,
                    ir,
                    annotations,
                    position,
                    (
                        id,
                        geometry,
                        cadmpeg_ir::scalar::IncreasingParameterInterval::new([0.0, end]),
                    ),
                    CarrierRecord {
                        section: section_name,
                        offset: row.offset,
                        tag: witness,
                        object: format_args!("{section_name}:{}", row.id),
                    },
                )?;
                settled_paths.insert(row.id.to_string());
                for (face, pcurve) in faces.into_iter().zip(pcurves) {
                    if let Some(pcurve) = pcurve {
                        sampled_pcurves.insert((row.id, face), pcurve);
                    }
                }
                model_curve_counts.insert(row.id, 1);
                if matches!(
                    witness,
                    "paired_cylinder_intersection" | "bounded_cylinder_intersection"
                ) {
                    proved_cylinder_intersections.insert(row.id);
                }
                continue;
            }
        }
        let [Some(first), Some(second)] = row.faces else {
            continue;
        };
        let cone_generator = if unresolved && !scan.surfaces.withholds_curve_charts(row.id) {
            let faces = [first.get(), second.get()];
            let surfaces = faces.map(|face| {
                surface_positions
                    .named(namespaces.prefix(face), face)
                    .and_then(NamedSurfaces::unique)
                    .map(|index| source_carriers.surface_geometry(&ir.geometry.surfaces[index]))
            });
            if let [Some(first_surface), Some(second_surface)] = surfaces {
                cone_generator::carrier(
                    ctx,
                    row.id,
                    faces,
                    [first_surface, second_surface],
                    &native_pcurves,
                    points,
                )?
            } else {
                None
            }
        } else {
            None
        };
        if unresolved
            && (cone_generator.is_some()
                || [first, second].into_iter().all(|face| {
                    surface_positions
                        .named(namespaces.prefix(face.get()), face.get())
                        .and_then(NamedSurfaces::unique)
                        .is_some_and(|position| {
                            matches!(
                                source_carriers.surface_geometry(&ir.geometry.surfaces[position]),
                                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
                            )
                        })
                }))
        {
            let generator = cone_generator.map(Ok).or_else(|| {
                crate::decode::sweep::revolution_carriers::generator_carrier(
                    &revolution_boundaries,
                    row,
                    points,
                )
            });
            match generator {
                Some(Ok(generator)) => {
                    let vis = scan.curves.visibility(row.id);
                    let section_name = vis.section;
                    let id = crate::identity::compose_checked::<CurveId>(vis.curve, row.id)?;
                    if position.is_none() {
                        model_curves.admit(id.as_str(), ir.geometry.curves.len());
                    }
                    source_carriers.settle_row_curve(
                        ctx,
                        ir,
                        annotations,
                        position,
                        (id, generator, None),
                        CarrierRecord {
                            section: section_name,
                            offset: row.offset,
                            tag: "stored_revolution_generator",
                            object: format_args!("{section_name}:{}", row.id),
                        },
                    )?;
                    model_curve_counts.insert(row.id, 1);
                    proved_generators.insert(row.id);
                    continue;
                }
                Some(Err(reason)) => {
                    losses.push(
                        crate::loss::CreoLossCode::RevolutionBoundaryIntervalUnresolved.note(
                            format!(
                                "Curve {} at byte {} on faces {} and {} remains native: {reason}",
                                row.id, row.offset, first, second
                            ),
                        ),
                    );
                    refused_revolution_ranges.insert(row.id);
                    continue;
                }
                None => {}
            }
        }
        let Some(position) = position else {
            continue;
        };
        let candidate = &mut ir.geometry.curves[position];
        let mut geometry = source_carriers.curve_geometry(candidate).clone();
        match crate::decode::sweep::revolution_carriers::circle_parameter_range(
            &revolution_boundaries,
            &mut geometry,
            [first.get(), second.get()],
            points,
            row.id,
            losses,
        ) {
            crate::decode::sweep::revolution_carriers::CircleInterval::Admitted(range) => {
                source_carriers.replace_curve_geometry(ctx, candidate, geometry)?;
                candidate.parameter_range = Some(range);
                revolution_ranges.insert(row.id, range);
            }
            crate::decode::sweep::revolution_carriers::CircleInterval::Unresolved => {
                refused_revolution_ranges.insert(row.id);
            }
            crate::decode::sweep::revolution_carriers::CircleInterval::Unrelated => {}
        }
    }
    cadmpeg_ir::report::loss::withdraw_all(
        losses,
        &crate::loss::CreoLossCode::SampledPcurveCarrierUnresolved.kind(),
        &settled_paths,
    );
    for (curve_id, interval) in resolve_complementary_semicircle_ranges(
        ctx,
        scan,
        ir,
        &model_curves,
        solved_vertices,
        &edge_vertices,
        source_carriers,
    )? {
        revolution_ranges.insert(curve_id, interval);
    }
    let planar_loop_circles = resolve_planar_loop_circle_ranges(
        ctx,
        scan,
        ir,
        &PlanarLoopCircleIndex {
            model_curves: &model_curves,
            surface_positions: &surface_positions,
            native_pcurves: &native_pcurves,
            chart_paths: &chart_paths,
            refused_revolution_ranges: &refused_revolution_ranges,
            existing_ranges: &revolution_ranges,
            solved_vertices,
            edge_vertices: &edge_vertices,
        },
        source_carriers,
    )?;
    for (curve_id, interval) in planar_loop_circles {
        revolution_ranges.insert(curve_id, interval);
    }
    let BrepFaceCandidateIndexes {
        mut loops_by_face,
        candidate_face_ids,
        boundary_curve_ids,
        legacy_nonvisible_face_reference_count,
    } = BrepFaceCandidateIndexes::from_scan(scan, &namespaces);
    let mut slit_curves = BTreeMap::new();
    for (face_id, loops) in &mut loops_by_face {
        let Some(surface) = surface_positions
            .named(namespaces.prefix(*face_id), *face_id)
            .and_then(NamedSurfaces::unique)
            .and_then(|position| ir.geometry.surfaces.get(position))
        else {
            continue;
        };
        let face = ruling_slits::SlitFace {
            face_id: *face_id,
            surface: source_carriers.surface_geometry(surface),
            incidence: &incidence,
            solved_vertices,
            native_pcurves: &native_pcurves,
        };
        let curves = ruling_slits::take(scan, &face, loops);
        if !curves.is_empty() {
            slit_curves.insert(*face_id, curves);
        }
    }
    let mut diagnostics = BrepTransferDiagnostics {
        candidate_face_count: candidate_face_ids.len(),
        legacy_nonvisible_face_reference_count,
        vertex_solve: solved_vertex_result.diagnostics,
        ..BrepTransferDiagnostics::default()
    };
    diagnostics.boundary_curve_count = boundary_curve_ids.len();
    diagnostics.boundary_curve_missing_incidence_count = boundary_curve_ids
        .iter()
        .filter(|curve_id| !native_edge_vertices.contains_key(curve_id))
        .count();
    diagnostics.boundary_curve_unsolved_vertex_count = boundary_curve_ids
        .iter()
        .filter(|curve_id| {
            native_edge_vertices.get(curve_id).is_some_and(|vertices| {
                vertices
                    .iter()
                    .any(|vertex| !solved_vertices.contains_key(&vertex.get()))
            })
        })
        .count();
    let mut eligible_faces = BTreeMap::new();
    let mut face_regions = BTreeMap::new();
    for face_id in candidate_face_ids {
        let Some(face_surface) = surface_positions.named(namespaces.prefix(face_id), face_id)
        else {
            diagnostics.reject_face(FaceAdmissionRejection::MissingSurfaceCarrier, face_id);
            continue;
        };
        let topology_bound_cylinder_sense = match &face_surface {
            NamedSurfaces::Unique(position) => {
                source_carriers.topology_bound_cylinder_sense(&ir.geometry.surfaces[*position].id)
            }
            NamedSurfaces::Duplicate => None,
        };
        if !face_orientations.contains_key(&face_id) && topology_bound_cylinder_sense.is_none() {
            diagnostics.reject_face(FaceAdmissionRejection::MissingOrientation, face_id);
            continue;
        }
        let NamedSurfaces::Unique(face_surface) = face_surface else {
            diagnostics.reject_face(FaceAdmissionRejection::AmbiguousSurfaceCarrier, face_id);
            continue;
        };
        let Some(loops) = loops_by_face.get(&face_id) else {
            diagnostics.reject_face(FaceAdmissionRejection::MissingLoops, face_id);
            continue;
        };
        let has_unresolved_boundary_vertices = loops.iter().any(|lp| {
            lp.half_edges()
                .iter()
                .any(|half_edge| !edge_vertices.contains_key(&half_edge.curve_id))
        });
        if has_unresolved_boundary_vertices {
            diagnostics.reject_face_with_detail(
                FaceAdmissionRejection::UnresolvedBoundaryVertices,
                FaceAdmissionDetail::unresolved_boundary(
                    face_id,
                    loops,
                    &edge_vertices,
                    &incidence,
                ),
            );
            continue;
        }
        let has_ambiguous_boundary_curve = loops.iter().any(|lp| {
            lp.half_edges().iter().any(|half_edge| {
                model_curve_counts
                    .get(&half_edge.curve_id)
                    .is_some_and(|count| *count > 1)
            })
        });
        if has_ambiguous_boundary_curve {
            diagnostics.reject_face(FaceAdmissionRejection::AmbiguousBoundaryCurve, face_id);
            continue;
        }
        let surface = &ir.geometry.surfaces[face_surface];
        let boundary = FaceBoundary {
            face_id,
            surface: source_carriers.surface_geometry(surface),
            incidence: &incidence,
            vertices: solved_vertices,
            native_pcurves: &native_pcurves,
            chart_paths: &chart_paths,
            curves: NativeCurveEvidence {
                model_curves: &ir.geometry.curves,
                curve_positions: &model_curves,
                source_carriers,
            },
        };
        let mut two_edge_loops_are_proven = true;
        for lp in loops.iter().filter(|lp| lp.half_edges().len() == 2) {
            if native_parameter_loop_polygon(ctx, lp, &boundary)?.is_none() {
                two_edge_loops_are_proven = false;
                break;
            }
        }
        if !two_edge_loops_are_proven {
            diagnostics.reject_face(FaceAdmissionRejection::TwoEdgeParameterProof, face_id);
            continue;
        }
        let mut regions =
            regions::planar_regions(ctx, loops, &boundary, regions::PolygonGroupMode::NestedOnly)?;
        if regions.is_none() {
            let mut ordered = ordered_face_loops(
                loops,
                planes.get(&face_id).copied(),
                &incidence,
                solved_vertices,
            );
            if ordered.is_none() {
                ordered = ordered_native_parameter_face_loops(ctx, loops, &boundary)?;
            }
            if ordered.is_none() {
                ordered = ordered_chart_polygon_hole_loops(ctx, loops, &boundary)?;
            }
            if ordered.is_none() {
                ordered = ordered_sampled_chart_face_loops(ctx, loops, &boundary)?;
            }
            if let Some(ordered) = ordered {
                eligible_faces.insert(face_id, ordered);
                continue;
            }
            regions = regions::partition(ctx, loops, &boundary)?;
        }
        if regions.is_none() {
            regions = disjoint_native_parameter_regions(ctx, loops, &boundary)?;
        }
        if regions.is_none() {
            regions = regions::planar_regions(
                ctx,
                loops,
                &boundary,
                regions::PolygonGroupMode::DisjointOnly,
            )?;
        }
        if regions.is_none() {
            regions = stated_regions::separate_regions(
                ctx,
                scan,
                &stated_regions::StatedFace {
                    face_id,
                    surface: source_carriers.surface_geometry(surface),
                    incidence: &incidence,
                    solved_vertices,
                    native_pcurves: &native_pcurves,
                    chart_paths: &chart_paths,
                },
                loops,
            )?;
        }
        if let Some(regions) = regions {
            eligible_faces.insert(face_id, regions.iter().flatten().copied().collect());
            face_regions.insert(face_id, regions);
        } else {
            diagnostics.reject_face(FaceAdmissionRejection::LoopOrdering, face_id);
        }
    }
    retain_complete_compact_frame_boundary_components(
        scan,
        &mut eligible_faces,
        (ir, &model_curves),
        source_carriers,
        losses,
    );
    crate::decode::sweep::revolution_carriers::retain_proved_boundaries(
        &mut eligible_faces,
        &refused_revolution_ranges,
        losses,
    );
    report_incomplete_compact_frame_components(scan, &eligible_faces, losses);
    let mut non_boundary_curves = exclude_carrier_only_shells(
        &namespaces,
        &mut eligible_faces,
        &mut face_regions,
        &edge_vertices,
        losses,
    );
    slit_curves.retain(|face_id, _| eligible_faces.contains_key(face_id));
    losses.extend(
        slit_curves
            .iter()
            .map(|(face_id, curves)| ruling_slits::native_loss(*face_id, curves)),
    );
    non_boundary_curves.extend(slit_curves.into_values().flatten());
    let ExcludedFaces {
        faces: unowned_face_ids,
        loop_curves: unowned_loop_curves,
        body_loop_curves,
        quilts,
    } = exclude_explicit_unowned_faces(scan, &mut eligible_faces, &mut face_regions, losses);
    diagnostics.admitted_face_count = eligible_faces.len();
    let BrepEligibleFaceIndexes {
        mut emitted_half_edges,
        mut face_curves,
        mut closed_single_edge_curves,
        row_offsets,
        curve_faces,
        eligible_face_ids,
    } = BrepEligibleFaceIndexes::from_faces(&eligible_faces, &joined_topology_rows);
    let mut admitted_components = admitted_face_components(scan, &eligible_face_ids);
    let mut eligible_regions = face_region_loops(&eligible_faces, face_regions)?;
    let BrepBodyIndexes {
        mut neutral_edge_curves,
        mut body_components,
    } = BrepBodyIndexes::from_components(
        scan,
        &admitted_components,
        &admitted_edge_curves,
        &eligible_regions,
        &eligible_face_ids,
        &curve_faces,
    );
    neutral_edge_curves.retain(|curve_id| {
        !non_boundary_curves.contains(curve_id) || body_loop_curves.contains(curve_id)
    });
    for component in &mut body_components {
        component
            .wire_curves
            .retain(|curve_id| neutral_edge_curves.contains(curve_id));
    }
    retain_body_topology(
        &mut admitted_components,
        &mut body_components,
        &mut neutral_edge_curves,
        &curve_faces,
        &unowned_loop_curves,
        &body_loop_curves,
        &unowned_face_ids,
    );
    let selected_body_count = crate::topology::selected_body_count(
        scan.framing
            .declared_body_count
            .or(scan.framing.solid_geometry_root.map(|_| 1)),
        scan.framing.first_quilt_ptr,
        admitted_components.len(),
    );
    let legacy_owned_body_count = matches!(
        scan.framing.layout,
        crate::container::Layout::LegacyAscii(_)
    )
    .then(|| {
        let mut body_ids = BTreeSet::new();
        for row in &scan.surfaces.row_owners {
            if let crate::surface::owners::SurfaceOwner::Body(id) = row.owner {
                body_ids.insert(id);
            }
        }
        (!body_ids.is_empty()).then_some(body_ids.len())
    })
    .flatten();
    let empty_component_count = body_components
        .iter()
        .filter(|component| component.faces.is_empty() && component.wire_curves.is_empty())
        .count();
    let explicit_single_body =
        scan.framing.declared_body_count == Some(1) || scan.framing.first_quilt_ptr == Some(0);
    let owned_grouping = ((!matches!(
        scan.framing.layout,
        crate::container::Layout::LegacyAscii(_)
    ) || legacy_owned_body_count.is_some())
        && (scan.framing.solid_geometry_root.is_some()
            || empty_component_count != 0
            || selected_body_count != Some(body_components.len())
            || !unowned_face_ids.is_empty()))
    .then(|| {
        surface_owned_body_components(
            scan,
            &admitted_components,
            &body_components,
            selected_body_count.or(legacy_owned_body_count),
            &unowned_face_ids,
        )
    })
    .flatten();
    let edges_without_position: Vec<_> = {
        let component_curves: BTreeSet<u32> = admitted_components
            .iter()
            .flat_map(|component| component.curve_ids().iter().copied())
            .collect();
        crate::identity::uniquely_identified_rows(&scan.curves.topology_rows, |row| row.id)
            .into_iter()
            .map(|row| row.id)
            .filter(|curve_id| {
                !edge_vertices.contains_key(curve_id)
                    && component_curves.contains(curve_id)
                    && layout_gives_edge(scan, *curve_id, &curve_faces, &eligible_face_ids)
                    && (!non_boundary_curves.contains(curve_id)
                        || body_loop_curves.contains(curve_id))
                    && curve_belongs_to_material_body(
                        *curve_id,
                        &curve_faces,
                        &unowned_loop_curves,
                        &body_loop_curves,
                        &unowned_face_ids,
                    )
                    && owned_grouping
                        .as_ref()
                        .is_none_or(|grouping| !grouping.native_curves.contains(curve_id))
            })
            .map(|curve_id| curve_id.to_string())
            .collect()
    };
    let owner_grouped = owned_grouping.is_some();
    let (mut body_components, empty_component_count) = if let Some(grouping) = owned_grouping {
        losses.extend(grouping.native_face_losses());
        neutral_edge_curves.retain(|curve_id| grouping.owned_curves.contains(curve_id));
        (grouping.bodies, 0)
    } else if explicit_single_body && empty_component_count == 0 && !body_components.is_empty() {
        (
            merge_body_components(body_components),
            empty_component_count,
        )
    } else {
        (body_components, empty_component_count)
    };
    let solved_point_count = solved_vertices.len();
    let mut point_ids = NumberedIdentityPositions::new(
        ir.geometry.points.iter().map(|item| item.id.as_str()),
        "creo:visibgeom:point#",
    );
    for (vertex_id, position) in solved_vertices {
        if point_ids.contains(*vertex_id) {
            continue;
        }
        let point_id = crate::identity::compose_checked::<PointId>(
            &crate::identity::VISIBGEOM_POINT,
            vertex_id,
        )?;
        annotations.exactness(&point_id, Exactness::Derived);
        let source_object =
            crate::identity::source_object(format_args!("topology:vertex#{vertex_id}"))?;
        let position = cadmpeg_ir::scalar::FinitePoint3::new(Point3::from(*position))
            .ok_or(Point::NON_FINITE_POSITION)
            .map_err(cadmpeg_core::CodecError::malformed)?;
        let point_position = ir.geometry.points.len();
        source_carriers.admit_point(ir, Point::new(point_id, position, Some(source_object)))?;
        point_ids.admit(
            ir.geometry.points[point_position].id.as_str(),
            point_position,
        );
    }
    diagnostics.body_count_mismatch = !owner_grouped
        && (scan.framing.solid_geometry_root.is_some()
            || (!body_components.is_empty() && selected_body_count != Some(body_components.len())));
    diagnostics.legacy_body_ownership_ambiguous =
        !owner_grouped && !legacy_body_ownership_is_unambiguous(scan, admitted_components.len());
    diagnostics.empty_component_count = empty_component_count;
    diagnostics.admitted_component_count = admitted_components.len();
    diagnostics.selected_body_count = selected_body_count;
    if diagnostics.body_count_mismatch
        || diagnostics.legacy_body_ownership_ambiguous
        || diagnostics.empty_component_count != 0
    {
        diagnostics.gated_faces = GatedComponents {
            namespaces: &namespaces,
            body_components: &body_components,
            eligible_regions: &eligible_regions,
            face_curves: &face_curves,
            neutral_edge_curves: &neutral_edge_curves,
            edge_vertices: &edge_vertices,
            native_pcurves: &native_pcurves,
            scan,
        }
        .face_records()?;
        losses.extend(quilts.face_ids().map(quilt_face_loss));
        return Ok(NativeBrepTransferSummary {
            topological_point_count: solved_point_count,
            diagnostics,
            ..NativeBrepTransferSummary::default()
        });
    }
    if !edges_without_position.is_empty() {
        losses.push(
            crate::loss::CreoLossCode::TopologyEdgeEndsUnresolved.note(format!(
                "Visible curve rows give no edge, because an end of each has no certain vertex with a known position: {}",
                edges_without_position.join(", ")
            )),
        );
    }
    let material_body_count = body_components.len();
    diagnostics.admitted_face_count = diagnostics
        .admitted_face_count
        .checked_add(quilts.face_ids().count())
        .ok_or_else(|| cadmpeg_core::CodecError::malformed("Creo admitted face count overflows"))?;
    let quilts = quilts.topology(&joined_topology_rows)?;
    for quilt in &quilts.bodies {
        neutral_edge_curves.extend(&quilt.wire_curves);
    }
    body_components.extend(quilts.bodies);
    eligible_regions.extend(quilts.regions);
    face_curves.extend(quilts.face_curves);
    closed_single_edge_curves.extend(quilts.closed_single_edge_curves);
    diagnostics.emitted_face_count = body_components
        .iter()
        .map(|component| component.faces.len())
        .sum();

    let used_vertices = used_brep_vertices(&neutral_edge_curves, &edge_vertices);
    let mut vertex_ids = NumberedIdentityPositions::new(
        ir.geometry.vertices.iter().map(|item| item.id.as_str()),
        "creo:visibgeom:vertex#",
    );
    let mut numbered_curves = NumberedIdentityPositions::new_with_prefixes(
        ir.geometry.curves.iter().map(|item| item.id.as_str()),
        &["creo:visibgeom:curve#", "creo:novisgeom:curve#"],
    );
    let mut exact_curves =
        ExactIdPositions::new(ir.geometry.curves.iter().map(|item| item.id.as_str()));
    let mut numbered_edges = NumberedIdentityPositions::new_with_prefixes(
        ir.geometry.edges.iter().map(|item| item.id.as_str()),
        &["creo:visibgeom:edge#", "creo:novisgeom:edge#"],
    );
    let mut exact_pcurves =
        ExactIdPositions::new(ir.geometry.pcurves.iter().map(|item| item.id.as_str()));
    let mut exact_surfaces =
        ExactIdPositions::new(ir.geometry.surfaces.iter().map(|item| item.id.as_str()));

    let mut sampled_sweep_circles = BTreeSet::new();
    let mut sampled_hole_circles = BTreeSet::new();
    for vertex_id in used_vertices {
        if vertex_ids.contains(vertex_id) {
            continue;
        }
        let vertex = crate::identity::compose_checked::<VertexId>(
            &crate::identity::VISIBGEOM_VERTEX,
            vertex_id,
        )?;
        let point_id = crate::identity::compose_checked::<PointId>(
            &crate::identity::VISIBGEOM_POINT,
            vertex_id,
        )?;
        annotations.exactness(&vertex, Exactness::Derived);
        ctx.charge_entities(1, "admit Creo model vertices")?;
        let vertex_position = ir.geometry.vertices.len();
        source_carriers.admit_vertex(ir, Vertex::new(vertex, point_id));
        vertex_ids.admit(
            ir.geometry.vertices[vertex_position].id.as_str(),
            vertex_position,
        );
    }
    let mut bounded_circle_curves: BTreeSet<_> = revolution_ranges.keys().copied().collect();
    for curve_id in &neutral_edge_curves {
        let [start, end] = edge_vertices[curve_id];
        let vis = scan.curves.visibility(*curve_id);
        let curve_section_name = vis.section;
        let curve = crate::identity::compose_checked::<CurveId>(vis.curve, *curve_id)?;
        let points = [solved_vertices[&start], solved_vertices[&end]];
        let unbacked_closed_edge = start == end
            && closed_single_edge_curves.contains(curve_id)
            && curve_faces.get(curve_id).is_some_and(|face_ids| {
                !face_ids
                    .iter()
                    .any(|face_id| native_pcurves.contains_key(&(*curve_id, *face_id)))
            });
        let model_curve_count = model_curve_counts[curve_id];
        let mut assumed_arc = false;
        let param_range = if model_curve_count == 0 {
            None
        } else if let Some(position) = exact_curves.unique(curve.as_str()) {
            let candidate = &mut ir.geometry.curves[position];
            let mut geometry = source_carriers.curve_geometry(candidate).clone();
            let mut refused_samples = None;
            let derived_line = (curve_evidence.derived_intersections.contains(&curve)
                || proved_generators.contains(curve_id))
                && matches!(geometry.solved(), Some(SolvedCurveGeometry::Line(_)));
            let mut range = if let Some(range) = ruled_curve_ranges.get(curve_id) {
                Some(*range)
            } else if stated_paths.contains_key(curve_id) {
                Some([0.0, 1.0])
            } else if derived_line {
                orient_line_edge_carrier(&mut geometry, points)
            } else if let Some(interval) = revolution_ranges.get(curve_id) {
                Some(interval.endpoints())
            } else {
                let mut range = orient_nonperiodic_nurbs_edge_carrier(ctx, &mut geometry, points)?;
                if range.is_none() {
                    range = line_edge_parameter_range(&mut geometry, points);
                }
                if range.is_none() {
                    range = orient_nonperiodic_conic_edge_carrier(&mut geometry, points);
                }
                if range.is_none() {
                    if let Some(faces) = curve_faces.get(curve_id).copied() {
                        let sampled_range = sampled_sweep_circle_range(
                            ctx,
                            scan,
                            &mut geometry,
                            (chart_paths.of(*curve_id), faces),
                            &ir.geometry.surfaces,
                            points,
                            source_carriers,
                        )?;
                        let unrelated = matches!(sampled_range, SampledCircleRange::Unrelated);
                        match sampled_range {
                            SampledCircleRange::Admitted(sampled_range) => {
                                range = Some(sampled_range);
                                sampled_sweep_circles.insert(*curve_id);
                            }
                            SampledCircleRange::Refused(loss) => refused_samples = Some(loss),
                            SampledCircleRange::Unrelated => {}
                        }
                        if unrelated {
                            range = pcurve_backed_periodic_conic_parameter_range(
                                ctx,
                                &mut geometry,
                                (*curve_id, faces),
                                &native_pcurves,
                                (&ir.geometry.surfaces, &surface_positions),
                                points,
                                source_carriers,
                            )?;
                            if range.is_none() {
                                range = crate::decode::analytic::pcurves::sampled_pcurve_periodic_conic_parameter_range(
                                    ctx,
                                    chart_paths.of(*curve_id),
                                    &mut geometry,
                                    (&ir.geometry.surfaces, &surface_positions),
                                    points,
                                    source_carriers,
                                )?;
                            }
                            match crate::decode::sweep::surfaces::sampled_hole_circle_range(
                                ctx,
                                scan,
                                &mut geometry,
                                (chart_paths.of(*curve_id), faces),
                                &ir.geometry.surfaces,
                                points,
                                source_carriers,
                            )? {
                                SampledCircleRange::Admitted(hole_range) => {
                                    range = Some(hole_range);
                                    sampled_hole_circles.insert(*curve_id);
                                }
                                SampledCircleRange::Refused(loss) => refused_samples = Some(loss),
                                SampledCircleRange::Unrelated => {}
                            }
                        }
                    }
                }
                let refused_bound_circle = refused_revolution_ranges.contains(curve_id);
                if range.is_none() && !refused_bound_circle {
                    if let Some(faces) = curve_faces.get(curve_id).copied() {
                        range = bounded_cylinder_circle_parameter_range(
                            scan,
                            &mut geometry,
                            faces,
                            (&ir.geometry.surfaces, &surface_positions),
                            points,
                            source_carriers,
                        );
                        if range.is_some() {
                            bounded_circle_curves.insert(*curve_id);
                        }
                    }
                }
                if range.is_none() && unbacked_closed_edge && !refused_bound_circle {
                    range = full_periodic_conic_edge_parameter_range(&geometry, points[0]);
                }
                if range.is_none() && unbacked_closed_edge {
                    range = full_periodic_nurbs_edge_parameter_range(ctx, &geometry, points[0])?;
                }
                range
            };
            if let (None, Some(accuracy)) = (range, scan.framing.model_accuracy) {
                if let Some(stated) = stated_edge_range(ctx, &mut geometry, points, accuracy)? {
                    range = Some(stated.range);
                    for (vertex, gap) in [start, end].into_iter().zip(stated.end_gaps) {
                        widen_gap(&mut vertex_gaps, vertex, gap);
                    }
                }
            }
            if range.is_none() && start != end && !refused_revolution_ranges.contains(curve_id) {
                let records = if chart_paths.of(*curve_id).is_empty() {
                    cap_chart_paths.of(*curve_id)
                } else {
                    chart_paths.of(*curve_id)
                };
                if let Some((stated, loss)) =
                    crate::decode::analytic::pcurves::conic_samples::parameter_range(
                        ctx,
                        records,
                        &mut geometry,
                        (&ir.geometry.surfaces, &surface_positions),
                        points,
                        source_carriers,
                    )?
                {
                    range = Some(stated);
                    assumed_arc = loss.is_some();
                    losses.extend(
                        loss.map(|loss| {
                            loss.with_entity(crate::identity::text(vis.edge, curve_id))
                        }),
                    );
                }
            }
            if range.is_none() {
                direct_line_edge_carrier(&mut geometry, points);
                if let Some(loss) = refused_samples {
                    losses.push(*loss);
                } else if start != end
                    && !refused_revolution_ranges.contains(curve_id)
                    && crate::decode::analytic::edges::conic_frame(&geometry)
                        .is_some_and(crate::decode::analytic::edges::ConicFrame::is_periodic)
                {
                    losses.push(crate::loss::CreoLossCode::ConicIntervalUnresolved.note(format!(
                        "Edge {curve_section_name}:{curve_id} has no stored evidence that selects its circular or elliptic arc"
                    )).with_entity(crate::identity::text(vis.edge, curve_id)));
                }
            }
            if range.is_some_and(|range| {
                (range[1] - range[0]).abs() < std::f64::consts::TAU - EPS_FULL_TURN_AGREE
            }) && matches!(
                geometry.solved(),
                Some(
                    SolvedCurveGeometry::Circle(_)
                        | SolvedCurveGeometry::Ellipse(_)
                        | SolvedCurveGeometry::Parabola(_)
                        | SolvedCurveGeometry::Hyperbola(_)
                )
            ) {
                bounded_circle_curves.insert(*curve_id);
            }
            source_carriers.replace_curve_geometry(ctx, candidate, geometry)?;
            range
        } else {
            None
        };
        let id = crate::identity::compose_checked::<EdgeId>(
            scan.curves.visibility(*curve_id).edge,
            *curve_id,
        )?;
        annotate(
            annotations,
            &id,
            curve_section_name,
            cadmpeg_core::decode::u64_from_index(row_offsets.get(curve_id).copied().unwrap_or(0)),
            "curve_topology_edge",
            if assumed_arc {
                Exactness::Inferred
            } else {
                Exactness::Derived
            },
        )?;
        ctx.charge_entities(1, "admit Creo model edges")?;
        let edge_position = ir.geometry.edges.len();
        source_carriers.admit_edge(
            ctx,
            ir,
            Edge {
                ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                    crate::identity::compose_checked(&crate::identity::VISIBGEOM_VERTEX, start)?,
                    crate::identity::compose_checked(&crate::identity::VISIBGEOM_VERTEX, end)?,
                )),
                tolerance: stated_paths.get(curve_id).copied(),
                ..Edge::new(
                    id,
                    cadmpeg_ir::topology::EdgeCarrier::new(
                        Some(crate::identity::copy_checked_id(curve.as_str())?),
                        param_range,
                    )
                    .map_err(cadmpeg_core::CodecError::malformed)?,
                )
            },
        )?;
        numbered_edges.admit(ir.geometry.edges[edge_position].id.as_str(), edge_position);
        if !exact_curves.contains(curve.as_str()) {
            let offset = row_offsets.get(curve_id).copied().unwrap_or(0);
            let curve_position = ir.geometry.curves.len();
            source_carriers.admit_row_curve(
                ctx,
                ir,
                annotations,
                curve,
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                    record: geometry_section_record(scan, offset)?,
                }),
                CarrierRecord {
                    section: curve_section_name,
                    offset,
                    tag: if curve_section_name == "NovisGeom" {
                        "opaque_native_nonvisible_curve_carrier"
                    } else {
                        "opaque_native_curve_carrier"
                    },
                    object: format_args!("{curve_section_name}:{curve_id}"),
                },
            )?;
            let admitted = ir.geometry.curves[curve_position].id.as_str();
            numbered_curves.admit(admitted, curve_position);
            exact_curves.admit(admitted, curve_position);
        }
    }

    for (vertex, gap) in &vertex_gaps {
        if let Some(position) = vertex_ids.unique(*vertex) {
            source_carriers.widen_vertex(&mut ir.geometry.vertices[position], *gap);
        }
    }
    emitted_half_edges.clear();
    emitted_half_edges.extend(
        body_components
            .iter()
            .flat_map(|component| component.faces.iter())
            .filter_map(|face_key| eligible_regions.get(face_key))
            .flatten()
            .flat_map(|lp| lp.half_edges().iter().copied()),
    );
    for (component_index, component) in body_components.iter().enumerate() {
        let faces = &component.faces;
        let component_curves = &component.wire_curves;
        let BrepComponentTopology {
            component_face_curves,
            wire_curves,
            face_vertices,
        } = BrepComponentTopology::from_component(
            component_curves,
            &face_curves,
            faces,
            &eligible_regions,
            &edge_vertices,
        );
        let closed = component_index < material_body_count
            && component_is_closed(
                &component_face_curves,
                &emitted_half_edges,
                &half_edges,
                faces,
            );

        let shell_specs =
            split_neutral_component_shells(faces, &wire_curves, &face_vertices, &edge_vertices);
        let (body_id, region_id, composed_shell_ids) =
            component_ids(component_index, shell_specs.len())?;
        annotations.exactness(&body_id, Exactness::Derived);
        annotations.exactness(&region_id, Exactness::Derived);

        let mut face_shell_ids = BTreeMap::<FaceRegionKey, ShellId>::new();
        let mut shell_ids = Vec::new();
        for (shell, shell_id) in shell_specs.iter().zip(composed_shell_ids) {
            annotations.exactness(&shell_id, Exactness::Derived);
            if shell.is_empty() {
                diagnostics.empty_component_count = diagnostics
                    .empty_component_count
                    .checked_add(1)
                    .ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("Creo empty component count overflows")
                    })?;
                continue;
            }
            let BrepShellReferences { edge_ids } =
                BrepShellReferences::from_shell(shell, &shell_id, &mut face_shell_ids, scan)?;
            ctx.charge_entities(1, "admit Creo model shells")?;
            let shell_entity = Shell::with_members(
                crate::identity::copy_checked_id(shell_id.as_str())?,
                crate::identity::copy_checked_id(region_id.as_str())?,
                edge_ids,
                Vec::new(),
            );
            ir.geometry.shells.push(shell_entity);
            shell_ids.push(shell_id);
        }
        ctx.charge_entities(1, "admit Creo model bodies")?;
        source_carriers.admit_body(
            ir,
            Body::new(
                crate::identity::copy_checked_id(body_id.as_str())?,
                if !wire_curves.is_empty() {
                    BodyKind::General
                } else if closed {
                    BodyKind::Solid
                } else {
                    BodyKind::Sheet
                },
            ),
        )?;
        ctx.charge_entities(1, "admit Creo model regions")?;
        ir.geometry.regions.push(Region::new(
            crate::identity::copy_checked_id(region_id.as_str())?,
            body_id,
            shell_ids,
        ));
        for face_key in faces {
            let native_loops = &eligible_regions[face_key];
            let BrepFaceReferences {
                face,
                shell_id,
                loop_ids,
                face_loops,
            } = BrepFaceReferences::from_loops(
                *face_key,
                &face_shell_ids[face_key],
                native_loops.len(),
            )?;
            let face_id = &face_key.source;
            let visible_row = namespaces.unique_visible_row(*face_id);
            let active_datum = namespaces.active_datum(*face_id);
            let active_plane = namespaces.active_plane(*face_id);
            let face_offset = visible_row
                .map(|row| row.offset)
                .or_else(|| active_datum.map(|datum| datum.offset_in_payload))
                .or_else(|| active_plane.map(|plane| plane.row.offset))
                .unwrap_or(0);
            let face_source_namespace =
                if visible_row.is_none() && (active_datum.is_some() || active_plane.is_some()) {
                    "ActDatums"
                } else if namespaces.prefix(*face_id) == "creo:novisgeom:surface#" {
                    "NovisGeom"
                } else {
                    "VisibGeom"
                };
            let surface = namespaces.surface_id(*face_id)?;
            let surface_prefix = namespaces.prefix(*face_id);
            if surface_positions.named(surface_prefix, *face_id).is_none() {
                source_carriers.admit_row_surface(
                    ctx,
                    ir,
                    annotations,
                    crate::identity::copy_checked_id(surface.as_str())?,
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                        record: geometry_section_record(scan, face_offset)?,
                    }),
                    CarrierRecord {
                        section: face_source_namespace,
                        offset: face_offset,
                        tag: "opaque_native_surface_carrier",
                        object: format_args!("{face_source_namespace}:{face_id}"),
                    },
                )?;
                let last_surface = ir.geometry.surfaces.len().checked_sub(1).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("admitted surface missing from IR")
                })?;
                surface_positions.admit(&ir.geometry.surfaces, last_surface);
                exact_surfaces.admit(ir.geometry.surfaces[last_surface].id.as_str(), last_surface);
            }
            let stored_sense = match face_orientations
                .get(face_id)
                .copied()
                .or_else(|| source_carriers.topology_bound_cylinder_sense(&surface))
            {
                Some(true) => Sense::Reversed,
                Some(false) | None => Sense::Forward,
            };
            let face_sense =
                if source_carriers.is_topology_bound_plane(&surface) && native_loops.len() == 1 {
                    surface_positions
                        .named(surface_prefix, *face_id)
                        .and_then(NamedSurfaces::unique)
                        .and_then(|position| {
                            topology_boundary_sense(
                                native_loops[0],
                                source_carriers.surface_geometry(&ir.geometry.surfaces[position]),
                                &incidence,
                                solved_vertices,
                                NativeCurveEvidence {
                                    model_curves: &ir.geometry.curves,
                                    curve_positions: &numbered_curves,
                                    source_carriers,
                                },
                            )
                        })
                        .unwrap_or(stored_sense)
                } else {
                    stored_sense
                };
            annotate(
                annotations,
                &face,
                "VisibGeom",
                cadmpeg_core::decode::u64_from_index(face_offset),
                "native_face",
                Exactness::Derived,
            )?;
            for loop_id in &loop_ids {
                annotate(
                    annotations,
                    loop_id,
                    "VisibGeom",
                    cadmpeg_core::decode::u64_from_index(face_offset),
                    "native_face_loop",
                    Exactness::Derived,
                )?;
            }
            ctx.charge_entities(1, "admit Creo model faces")?;
            let face_surface = surface_positions
                .named(surface_prefix, *face_id)
                .and_then(NamedSurfaces::unique);
            let face_loops = state_face_loops(
                face_loops,
                &face,
                (face_source_namespace, *face_id),
                face_surface.map(|position| {
                    source_carriers.surface_geometry(&ir.geometry.surfaces[position])
                }),
                losses,
            );
            source_carriers.admit_face(
                ir,
                Face::new(
                    crate::identity::copy_checked_id(face.as_str())?,
                    shell_id,
                    surface,
                    face_sense,
                    face_loops,
                ),
            );
            losses.extend(inferred_owner_loss(scan, *face_id));
            for (native_loop, loop_id) in native_loops.iter().zip(loop_ids) {
                let ring = native_loop_ring(native_loop, *face_id)?;
                ctx.charge_entities(1, "admit Creo model loops")?;
                ir.geometry.loops.push(IrLoop {
                    id: crate::identity::copy_checked_id(loop_id.as_str())?,
                    face: crate::identity::copy_checked_id(face.as_str())?,
                    boundary: cadmpeg_ir::topology::LoopBoundary::Ring(ring),
                });
                for half_edge in native_loop.half_edges() {
                    let id = coedge_id(*half_edge)?;
                    let twin = HalfEdgeId {
                        curve_id: half_edge.curve_id,
                        side: half_edge.side.flip(),
                    };
                    let radial_next = if emitted_half_edges.contains(&twin) {
                        coedge_id(twin)?
                    } else {
                        crate::identity::copy_checked_id(id.as_str())?
                    };
                    annotate(
                        annotations,
                        &id,
                        "VisibGeom",
                        cadmpeg_core::decode::u64_from_index(
                            row_offsets.get(&half_edge.curve_id).copied().unwrap_or(0),
                        ),
                        "native_half_edge",
                        Exactness::Derived,
                    )?;
                    let native_candidates = native_pcurves.get(&(half_edge.curve_id, *face_id));
                    let ruled_face = ruled_face_ids.contains(face_id);
                    let mut refusal = crate::lane_refusal::LaneRefusals::new();
                    let refusal_cell = &mut refusal;
                    let native_selection = if ruled_face {
                        None
                    } else if let Some(candidates) = native_candidates {
                        let inputs = (|| {
                            let traversal = incidence.get(half_edge)?.ends(solved_vertices)?;
                            let surface = &ir.geometry.surfaces[face_surface?];
                            Some((source_carriers.surface_geometry(surface), traversal))
                        })();
                        match inputs {
                            Some((surface, traversal)) => {
                                unique_oriented_native_pcurve(ctx, surface, candidates, traversal)?
                            }
                            None => None,
                        }
                    } else {
                        None
                    };
                    let bounded_circle = bounded_circle_curves.contains(&half_edge.curve_id);
                    let native_authoritative = native_selection.is_some() && !bounded_circle;
                    let derived_pcurve = if native_authoritative || ruled_face {
                        None
                    } else {
                        (|| -> Option<_> {
                            let surface = &ir.geometry.surfaces[face_surface?];
                            let curve = numbered_curves
                                .unique(half_edge.curve_id)
                                .map(|position| &ir.geometry.curves[position])?;
                            let edge = numbered_edges
                                .unique(half_edge.curve_id)
                                .map(|position| &ir.geometry.edges[position])?;
                            let surface = source_carriers.surface_geometry(surface);
                            let curve = source_carriers.curve_geometry(curve);
                            let range = source_carriers.source_edge_parameter_range(edge);
                            let (geometry, tag) = planar_curve_pcurve(
                                surface,
                                curve,
                                &format_args!(
                                    "VisibGeom curve-topology row {} on face {face_id}",
                                    half_edge.curve_id
                                ),
                                refusal_cell,
                            )
                            .map(|geometry| (geometry, "projected_planar_pcurve"))
                            .or_else(|| {
                                let middle =
                                    range.map_or(0.0, |[from, to]| f64::midpoint(from, to));
                                revolved_curve_pcurve(surface, curve, middle)
                            })?;
                            Some((
                                geometry,
                                range,
                                row_offsets.get(&half_edge.curve_id).copied().unwrap_or(0),
                                tag,
                            ))
                        })()
                    };
                    let skip_sampled_chart =
                        native_authoritative || derived_pcurve.is_some() || ruled_face;
                    let sampled_chart_pcurve = if skip_sampled_chart {
                        None
                    } else {
                        let record = exactly_one(
                            chart_paths
                                .of(half_edge.curve_id)
                                .iter()
                                .filter(|record| record.faces.contains(face_id)),
                        );
                        if let Some(record) = record {
                            let index = usize::from(record.faces[0] != *face_id);
                            let corners = (|| {
                                let binding = incidence.get(half_edge)?;
                                let end = binding.end_vertex_id?;
                                Some([
                                    *solved_vertices.get(&binding.start_vertex_id.get())?,
                                    *solved_vertices.get(&end.get())?,
                                ])
                            })();
                            let gap = match (face_surface, corners) {
                                (Some(position), Some(corners)) => {
                                    sampled_curve::chart_path_end_gap(
                                        ctx,
                                        record,
                                        index,
                                        source_carriers
                                            .surface_geometry(&ir.geometry.surfaces[position]),
                                        corners,
                                    )?
                                }
                                _ => None,
                            }
                            .map(|gap| source_carriers.millimetres(gap));
                            let missed =
                                gap.filter(|gap| *gap > cadmpeg_ir::units::COINCIDENCE_TOLERANCE);
                            if let Some(gap) = missed {
                                refusal_cell.note(
                                    format_args!(
                                        "Stored path of curve {} on face {face_id}",
                                        half_edge.curve_id
                                    ),
                                    &format_args!(
                                        "the path ends {gap:.6} mm from a vertex of its edge"
                                    ),
                                );
                            }
                            let built = if missed.is_some() {
                                None
                            } else {
                                sampled_curve::chart_pcurve(ctx, record, index)?
                            };
                            built.map(|geometry| {
                                (
                                    geometry,
                                    Some([0.0, 1.0]),
                                    record.offset,
                                    "sampled_chart_pcurve",
                                )
                            })
                        } else {
                            None
                        }
                    };
                    let pcurve_geometry = derived_pcurve.or(sampled_chart_pcurve).or_else(|| {
                        native_selection.filter(|_| !bounded_circle).and_then(
                            |crate::decode::analytic::pcurves::OrientedNativePcurve {
                                 endpoints,
                                 offset,
                             }| {
                                Some((
                                    line_pcurve(endpoints[0], endpoints[1])?,
                                    Some([0.0, 1.0]),
                                    offset,
                                    "native_endpoint_pcurve",
                                ))
                            },
                        )
                    });
                    let pcurve_geometry = if ruled_face {
                        ruled_boundaries
                            .get(&(half_edge.curve_id, *face_id))
                            .filter(|boundary| {
                                numbered_curves
                                    .unique(half_edge.curve_id)
                                    .and_then(|position| ir.geometry.curves.get(position))
                                    .is_some_and(|curve| {
                                        boundary
                                            .matches_carrier(source_carriers.curve_geometry(curve))
                                    })
                            })
                            .and_then(|boundary| {
                                let [start, end] = boundary.path;
                                Some((
                                    line_pcurve(start, end)?,
                                    Some([0.0, 1.0]),
                                    boundary.offset,
                                    "ruled_chart_pcurve",
                                ))
                            })
                    } else {
                        pcurve_geometry
                    };
                    let intersection_pcurve =
                        proved_cylinder_intersections.contains(&half_edge.curve_id);
                    let pcurve_geometry = if let Some(geometry) =
                        sampled_pcurves.remove(&(half_edge.curve_id, *face_id))
                    {
                        Some((
                            geometry,
                            Some([0.0, 1.0]),
                            row_offsets.get(&half_edge.curve_id).copied().unwrap_or(0),
                            "sampled_surface_intersection_pcurve",
                        ))
                    } else if intersection_pcurve {
                        let polar = (|| {
                            let surface = &ir.geometry.surfaces[face_surface?];
                            let curve =
                                &ir.geometry.curves[numbered_curves.unique(half_edge.curve_id)?];
                            let geometry = cylinder_intersection::projected_pcurve(
                                &surface.geometry,
                                &curve.geometry,
                            )?;
                            Some((
                                geometry,
                                Some([0.0, 1.0]),
                                row_offsets.get(&half_edge.curve_id).copied().unwrap_or(0),
                                "paired_cylinder_intersection_pcurve",
                            ))
                        })();
                        let stored = pcurve_geometry.as_ref().map(|(_, _, _, tag)| *tag);
                        if stored_path_replaces_polar(
                            stored,
                            polar.as_ref().map(|(geometry, _, _, _)| geometry),
                        ) {
                            pcurve_geometry
                        } else {
                            polar
                        }
                    } else {
                        pcurve_geometry
                    };
                    if intersection_pcurve && pcurve_geometry.is_none() {
                        losses.push(crate::loss::CreoLossCode::CylinderIntersectionPcurveUnresolved.note(
                            format!("Cylinder intersection {} on face {face_id} has no admitted polar projection", half_edge.curve_id),
                        ));
                    }
                    let sampled_plane = (sampled_sweep_circles.contains(&half_edge.curve_id)
                        || sampled_hole_circles.contains(&half_edge.curve_id))
                        && face_surface.is_some_and(|position| {
                            matches!(
                                source_carriers.surface_geometry(&ir.geometry.surfaces[position]),
                                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
                            )
                        });
                    let pcurve_geometry = if sampled_plane {
                        (|| {
                            let surface = &ir.geometry.surfaces[face_surface?];
                            let curve =
                                &ir.geometry.curves[numbered_curves.unique(half_edge.curve_id)?];
                            let edge =
                                &ir.geometry.edges[numbered_edges.unique(half_edge.curve_id)?];
                            let geometry = planar_curve_pcurve(
                                source_carriers.surface_geometry(surface),
                                source_carriers.curve_geometry(curve),
                                &format_args!(
                                    "Sampled sweep curve {} on face {face_id}",
                                    half_edge.curve_id
                                ),
                                refusal_cell,
                            )?;
                            Some((
                                geometry,
                                source_carriers.source_edge_parameter_range(edge),
                                row_offsets.get(&half_edge.curve_id).copied().unwrap_or(0),
                                if sampled_hole_circles.contains(&half_edge.curve_id) {
                                    "sampled_hole_planar_pcurve"
                                } else {
                                    "sampled_sweep_planar_pcurve"
                                },
                            ))
                        })()
                    } else {
                        pcurve_geometry
                    };
                    if sampled_plane && pcurve_geometry.is_none() {
                        refusal_cell.note(
                            format_args!(
                                "Sampled sweep curve {} on face {face_id}",
                                half_edge.curve_id
                            ),
                            &"the complete circular boundary has no admitted plane projection",
                        );
                    }
                    let refused = refusal.take_records();
                    if pcurve_geometry.is_none() {
                        if refused.is_empty() && native_candidates.is_some() && !intersection_pcurve
                        {
                            push_untransferred_pcurve_loss(
                                losses,
                                half_edge.curve_id,
                                *face_id,
                                "no single stored pcurve follows the edge",
                            );
                        }
                        for record in refused {
                            push_untransferred_pcurve_loss(
                                losses,
                                half_edge.curve_id,
                                *face_id,
                                record,
                            );
                        }
                    }
                    let sense = native_coedge_sense(half_edge.side);
                    let mut pcurves = Vec::new();
                    if let Some((geometry, range, offset, tag)) = pcurve_geometry {
                        let pieces = match face_surface {
                            Some(position) => pieces_between_poles(
                                source_carriers.surface_geometry(&ir.geometry.surfaces[position]),
                                geometry,
                                range,
                            ),
                            None => vec![(geometry, range)],
                        };
                        let whole = pieces.len() == 1;
                        for (index, (geometry, range)) in pieces.into_iter().enumerate() {
                            let parameter_range =
                                match range.map(cadmpeg_ir::scalar::FiniteVector::new) {
                                    Some(None) => {
                                        pcurves.clear();
                                        break;
                                    }
                                    Some(range) => range,
                                    None => None,
                                };
                            let pcurve = pcurve_id(half_edge.curve_id, *face_id, index)?;
                            if !exact_pcurves.contains(pcurve.as_str()) {
                                let pcurve_position = ir.geometry.pcurves.len();
                                let record = Pcurve {
                                    id: crate::identity::copy_checked_id(pcurve.as_str())?,
                                    geometry,
                                    metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                                        None,
                                        parameter_range,
                                        None,
                                    ),
                                };
                                if tag == "paired_cylinder_intersection_pcurve" {
                                    ir.geometry.pcurves.push(record);
                                } else if !source_carriers.admit_pcurve_indexed(
                                    ctx,
                                    ir,
                                    record,
                                    &namespaces.surface_id(*face_id)?,
                                    &exact_surfaces,
                                )? {
                                    push_untransferred_pcurve_loss(
                                        losses,
                                        half_edge.curve_id,
                                        *face_id,
                                        "a coordinate of its path has no finite value in millimetres",
                                    );
                                    pcurves.clear();
                                    break;
                                }
                                ctx.charge_entities(1, "admit Creo model pcurves")?;
                                annotate(
                                    annotations,
                                    &pcurve,
                                    "VisibGeom",
                                    cadmpeg_core::decode::u64_from_index(offset),
                                    tag,
                                    Exactness::Derived,
                                )?;
                                exact_pcurves.admit(
                                    ir.geometry.pcurves[pcurve_position].id.as_str(),
                                    pcurve_position,
                                );
                            }
                            pcurves.push(match range.filter(|_| !whole) {
                                Some(range) => {
                                    PcurveUse::over(pcurve, range, sense == Sense::Reversed)
                                        .map_err(cadmpeg_core::CodecError::malformed)?
                                }
                                None => PcurveUse::new(pcurve),
                            });
                        }
                        if sense == Sense::Reversed {
                            pcurves.reverse();
                        }
                    }
                    ctx.charge_entities(1, "admit Creo model coedges")?;
                    source_carriers.admit_coedge(
                        ctx,
                        ir,
                        Coedge {
                            pcurves,
                            ..Coedge::new(
                                id,
                                crate::identity::copy_checked_id(loop_id.as_str())?,
                                crate::identity::compose_checked(
                                    scan.curves.visibility(half_edge.curve_id).edge,
                                    half_edge.curve_id,
                                )?,
                                radial_next,
                                sense,
                            )
                        },
                    )?;
                }
            }
        }
    }
    Ok(NativeBrepTransferSummary {
        topological_point_count: solved_point_count,
        native_topological_edge_count: neutral_edge_curves.len(),
        diagnostics,
    })
}
