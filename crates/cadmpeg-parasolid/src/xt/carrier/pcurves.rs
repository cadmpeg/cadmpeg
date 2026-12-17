// SPDX-License-Identifier: Apache-2.0
//! Intersection pcurve completion, edge incidence, and boundary transfer.

use super::blend::{
    blend_boundary_parameter_from_contact_pcurve,
    blend_boundary_parameter_from_support_pcurve_with_budget,
    blend_support_parameter_from_source_pcurve,
    blend_support_section_boundary_with_index_and_budget, blend_surface_definition_with_index,
    blend_surface_parameter_grid_with_index_and_budget,
    blend_surface_parameters_for_fit_with_grid_and_budget,
    blend_surface_point_inner_with_index_and_budget, closest_spine_parameter_with_index_and_budget,
    decoded_surface_point_inner_with_budget, decoded_surface_point_with_geometry_and_budget,
    spine_contact_pcurve_with_index, BlendContactSeedCache, BlendParameterGrid,
    BoundaryInverseTarget, CircularBlendDefinition,
};
use super::geometry_work::projections::Projections;
#[cfg(any(test, feature = "test-support"))]
use super::geometry_work::MAX_ADAPTIVE_GEOMETRY_WORK;
use super::geometry_work::{GeometryWorkBudget, MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK};
use super::nurbs_fit::fit_nurbs_surface_parameter;
use super::offset::{
    offset_surface_parameters_with_tolerance_with_index_and_budget,
    refine_offset_surface_parameters_with_index_and_budget, surface_parameter_domain_with_index,
    surface_parameter_periods_with_index, unwrap_periodic_lane,
};
use super::support_uv::{
    attempt_in_order_conflict_aware, attempt_in_order_conflict_aware_with_speculation,
    blend_spine_cache_fit_tolerance_with_index, is_blend_surface, linear_knots,
    parameterization_equivalent_surfaces_with_index, pcurve_holds_null_parameter, BlendGrids,
    CompletionLedger, LaneAttemptStop, LaneGrids, TakeOutcome,
};
use crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use crate::xt::identity::{XtAnnotationSite, XtIdScope, XtIdentityKind, XtProfiles};
use crate::xt::node_kind::NodeKind;
use crate::xt::topology::{Graph, Node};
use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::analytic_surface_parameters;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::eval::model_curve_point_by_id;
use cadmpeg_ir::eval::model_surface_partials_by_id;
use cadmpeg_ir::eval::model_surface_point_by_id;
use cadmpeg_ir::eval::nurbs_curve_speed_bound;
use cadmpeg_ir::eval::nurbs_surface_isocurve;
use cadmpeg_ir::eval::nurbs_surface_parameter_within_nonnegative_tolerance_with_budget;
use cadmpeg_ir::eval::pcurve_tangent;
use cadmpeg_ir::eval::surface_second_partials;
use cadmpeg_ir::eval::EvaluationFailure;
use cadmpeg_ir::geometry::{
    intersection_curves::TolerantIntersectionParameterization,
    nurbs::{NurbsCurve, NurbsSurface, SurfaceParameterAxis},
    pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles, PolarNurbsPoles, PolarPcurveNurbs},
    procedural_curves::ProceduralCurveDefinition,
    Curve, CurveGeometry, ProceduralCurve, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, ProceduralCurveId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::FinitePoint2;
use cadmpeg_ir::units::FiniteVector3;
use cadmpeg_ir::AnnotationBuilder;
use std::collections::{BTreeMap, BTreeSet};

const EPS_PCURVES_EXACT_ANALYTIC_ISOCURVE_PCURVE_E10: f64 = 1.0e-10;
const EPS_PCURVES_BLEND_BOUNDARY_SPINE_GEOMETRY_MATCHES_E8: f64 = 1.0e-8;

/// Certified endpoint witnesses of pcurves, keyed by curve and surface.
pub(crate) type EndpointWitnesses =
    BTreeMap<(CurveId, SurfaceId), Vec<(PcurveGeometry, [f64; 2], [Point3; 2])>>;

/// Return the certified endpoint witnesses of one candidate pcurve.
pub fn endpoint_witness_for_candidate(
    witnesses: &EndpointWitnesses,
    key: &(CurveId, SurfaceId),
    pcurve: &PcurveGeometry,
    parameter_range: [f64; 2],
) -> Option<[Point3; 2]> {
    witnesses
        .get(key)?
        .iter()
        .find_map(|(candidate, candidate_range, endpoints)| {
            (candidate == pcurve && *candidate_range == parameter_range).then_some(*endpoints)
        })
}

/// Return the parameter range of one pcurve carrier.
pub(crate) fn pcurve_parameter_range(geometry: &PcurveGeometry) -> Option<[f64; 2]> {
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return None;
    };
    ordered_parameter_range([*nurbs.knots().first()?, *nurbs.knots().last()?])
}

/// Return a finite ascending parameter range, when it is nonempty.
pub(crate) fn ordered_parameter_range(mut range: [f64; 2]) -> Option<[f64; 2]> {
    if !range.iter().all(|value| value.is_finite()) || range[0] == range[1] {
        return None;
    }
    if range[0] > range[1] {
        range.swap(0, 1);
    }
    Some(range)
}

pub(super) fn vertex_point_positions(ir: &CadIr) -> Lookup<VertexId, Point3> {
    let mut point_positions = Lookup::default();
    for point in &ir.geometry.points {
        let point_key = &point.id;

        point_positions
            .entry(point_key)
            .or_insert(point.position().get());
    }
    let mut vertices = Lookup::default();
    for vertex in &ir.geometry.vertices {
        let Some(position) = point_positions.get(&vertex.point).copied() else {
            continue;
        };
        vertices.insert(vertex.id.clone(), position);
    }
    vertices
}

pub(super) fn edge_indices_by_curve(ir: &CadIr) -> BTreeMap<CurveId, Vec<usize>> {
    let mut indices = BTreeMap::new();
    for (index, edge) in ir.geometry.edges.iter().enumerate() {
        let Some(curve) = edge.curve() else {
            continue;
        };
        let curve_key = curve.clone();

        let group = indices.entry(curve_key).or_insert_with(Vec::new);

        group.push(index);
    }
    indices
}

/// The start ordinals of the entities one incidence index scans.
#[derive(Clone, Copy, Default)]
pub(crate) struct IntersectionEntityStarts {
    /// Start ordinal of the model loops.
    pub(crate) loops: usize,
    /// Start ordinal of the model faces.
    pub(crate) faces: usize,
    /// Start ordinal of the model edges.
    pub(crate) edges: usize,
    /// Start ordinal of the model coedges.
    pub(crate) coedges: usize,
    /// Start ordinal of the model pcurves.
    pub(crate) pcurves: usize,
    /// Start ordinal of the model procedural curves.
    pub(crate) procedural_curves: usize,
}

type Lookup<K, V> = std::collections::HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;

/// The stream-scoped index of intersection support and pcurve incidence.
#[derive(Default)]
pub(crate) struct IntersectionIncidenceIndex {
    curves: Vec<CurveId>,
    curve_ids: Lookup<CurveId, usize>,
    surfaces: Vec<SurfaceId>,
    surface_ids: Lookup<SurfaceId, usize>,
    pcurve_ids: Lookup<PcurveId, usize>,
    pcurve_arena_indices: Vec<Option<usize>>,
    face_ids: Lookup<FaceId, usize>,
    face_surfaces: Vec<Option<usize>>,
    loop_faces: Lookup<LoopId, usize>,
    edge_curves: Lookup<EdgeId, (usize, usize)>,
    next_edge_index: usize,
    incident_surfaces: Vec<Vec<usize>>,
    edge_surfaces: Vec<Lookup<usize, Vec<usize>>>,
    incident_pcurves: Lookup<(usize, usize), Vec<usize>>,
    procedural_by_curve: Vec<Vec<usize>>,
}

impl IntersectionIncidenceIndex {
    fn intern_curve(&mut self, curve: &CurveId) -> usize {
        if let Some(&idx) = self.curve_ids.get(curve) {
            return idx;
        }
        let idx = self.curves.len();
        self.curves.push(curve.clone());
        self.curve_ids.insert(curve.clone(), idx);
        self.incident_surfaces.push(Vec::new());
        self.edge_surfaces.push(Lookup::default());
        self.procedural_by_curve.push(Vec::new());
        idx
    }

    fn intern_surface(&mut self, surface: &SurfaceId) -> usize {
        if let Some(&idx) = self.surface_ids.get(surface) {
            return idx;
        }
        let idx = self.surfaces.len();
        self.surfaces.push(surface.clone());
        self.surface_ids.insert(surface.clone(), idx);
        idx
    }

    fn intern_face(&mut self, face: &FaceId) -> usize {
        if let Some(&idx) = self.face_ids.get(face) {
            return idx;
        }
        let idx = self.face_surfaces.len();
        self.face_surfaces.push(None);
        self.face_ids.insert(face.clone(), idx);
        idx
    }

    fn intern_pcurve_parts(
        pcurve_ids: &mut Lookup<PcurveId, usize>,
        pcurve_arena_indices: &mut Vec<Option<usize>>,
        pcurve: &PcurveId,
    ) -> usize {
        if let Some(&idx) = pcurve_ids.get(pcurve) {
            return idx;
        }
        let idx = pcurve_arena_indices.len();
        pcurve_arena_indices.push(None);
        pcurve_ids.insert(pcurve.clone(), idx);
        idx
    }

    fn intern_pcurve(&mut self, pcurve: &PcurveId) -> usize {
        Self::intern_pcurve_parts(&mut self.pcurve_ids, &mut self.pcurve_arena_indices, pcurve)
    }

    fn index_stream(&mut self, ir: &CadIr, starts: IntersectionEntityStarts) -> Vec<usize> {
        for loop_ in ir.geometry.loops.iter().skip(starts.loops) {
            let face_idx = self.intern_face(&loop_.face);
            self.loop_faces.insert(loop_.id.clone(), face_idx);
        }
        for face in ir.geometry.faces.iter().skip(starts.faces) {
            let face_idx = self.intern_face(&face.id);
            let surface_idx = self.intern_surface(&face.surface);
            self.face_surfaces[face_idx] = Some(surface_idx);
        }
        for edge in ir.geometry.edges.iter().skip(starts.edges) {
            let Some(curve) = edge.curve() else {
                continue;
            };
            let curve_idx = self.intern_curve(curve);
            if let Some((_, existing_curve)) = self.edge_curves.get_mut(&edge.id) {
                *existing_curve = curve_idx;
            } else {
                let edge_idx = self.next_edge_index;
                self.next_edge_index += 1;
                self.edge_curves
                    .insert(edge.id.clone(), (edge_idx, curve_idx));
            }
        }
        self.index_new_pcurves(ir, starts.pcurves);

        let mut affected_seen = vec![false; self.curves.len()];
        let mut affected_curves = Vec::new();
        let owners = ir.geometry.procedural_curve_owners();
        for (index, procedural) in ir
            .geometry
            .procedural_curves
            .iter()
            .enumerate()
            .skip(starts.procedural_curves)
        {
            let Some(owner) = owners.get(procedural.id.as_str()) else {
                continue;
            };
            let curve_idx = self.intern_curve(owner);
            self.procedural_by_curve[curve_idx].push(index);
            while affected_seen.len() <= curve_idx {
                affected_seen.push(false);
            }
            if !affected_seen[curve_idx] {
                affected_seen[curve_idx] = true;
                affected_curves.push(curve_idx);
            }
        }
        for coedge in ir.geometry.coedges.iter().skip(starts.coedges) {
            let Some(&(edge_idx, curve_idx)) = self.edge_curves.get(&coedge.edge) else {
                continue;
            };
            let Some(surface_idx) = self
                .loop_faces
                .get(&coedge.owner_loop)
                .and_then(|&face_idx| self.face_surfaces.get(face_idx).copied().flatten())
            else {
                continue;
            };
            let edge_surfaces = self.edge_surfaces[curve_idx].entry(edge_idx).or_default();
            if !edge_surfaces.contains(&surface_idx) {
                edge_surfaces.push(surface_idx);
            }
            let surfaces = &mut self.incident_surfaces[curve_idx];
            if !surfaces.contains(&surface_idx) {
                surfaces.push(surface_idx);
            }
            let pcurves = self
                .incident_pcurves
                .entry((curve_idx, surface_idx))
                .or_default();
            for pcurve in &coedge.pcurves {
                let pcurve_handle = Self::intern_pcurve_parts(
                    &mut self.pcurve_ids,
                    &mut self.pcurve_arena_indices,
                    &pcurve.pcurve,
                );
                if !pcurves.contains(&pcurve_handle) {
                    pcurves.push(pcurve_handle);
                }
            }
            while affected_seen.len() <= curve_idx {
                affected_seen.push(false);
            }
            if !affected_seen[curve_idx] {
                affected_seen[curve_idx] = true;
                affected_curves.push(curve_idx);
            }
        }
        affected_curves.sort_by(|&left, &right| self.curves[left].cmp(&self.curves[right]));
        affected_curves
    }

    fn index_new_pcurves(&mut self, ir: &CadIr, start: usize) {
        for (index, pcurve) in ir.geometry.pcurves.iter().enumerate().skip(start) {
            let handle = self.intern_pcurve(&pcurve.id);
            self.pcurve_arena_indices[handle].get_or_insert(index);
        }
    }

    fn complete_supports(&self, ir: &mut CadIr, affected_curves: &[usize]) {
        for &curve_idx in affected_curves {
            let Some(incident) = self.incident_surfaces.get(curve_idx) else {
                continue;
            };
            let Some(procedural_indices) = self.procedural_by_curve.get(curve_idx) else {
                continue;
            };
            for &procedural_index in procedural_indices {
                let Some(procedural) = ir.geometry.procedural_curves.get_mut(procedural_index)
                else {
                    continue;
                };
                let Some(context) = procedural.intersection_context_mut() else {
                    continue;
                };

                let missing = context
                    .sides()
                    .iter()
                    .enumerate()
                    .filter_map(|(index, side)| side.surface.is_none().then_some(index))
                    .collect::<Vec<_>>();
                if missing.len() != 1 {
                    continue;
                }
                let unnamed = |&&surface_idx: &&usize| {
                    let surface = &self.surfaces[surface_idx];
                    !context
                        .sides()
                        .iter()
                        .any(|side| side.surface.as_ref() == Some(surface))
                };
                let candidates = incident.iter().filter(unnamed).copied().collect::<Vec<_>>();
                // Several unnamed incident surfaces leave the support to the
                // one surface that every edge of the curve lies on.
                let surface_idx = match candidates.as_slice() {
                    [] => continue,
                    [surface_idx] => *surface_idx,
                    _ => {
                        let Some(edges) = self.edge_surfaces.get(curve_idx) else {
                            continue;
                        };
                        let mut common = candidates.into_iter().filter(|surface_idx| {
                            edges.values().all(|set| set.contains(surface_idx))
                        });
                        let (Some(surface_idx), None) = (common.next(), common.next()) else {
                            continue;
                        };
                        surface_idx
                    }
                };
                context.set_surface(missing[0], Some(self.surfaces[surface_idx].clone()));
            }
        }
    }

    fn complete_pcurves(&self, ir: &mut CadIr, affected_curves: &[usize]) {
        for &curve_idx in affected_curves {
            let Some(procedural_indices) = self.procedural_by_curve.get(curve_idx) else {
                continue;
            };
            for &procedural_index in procedural_indices {
                let Some(procedural) = ir.geometry.procedural_curves.get_mut(procedural_index)
                else {
                    continue;
                };
                let Some(context) = procedural.intersection_context_mut() else {
                    continue;
                };

                for index in 0..context.sides().len() {
                    let side = &context.sides()[index];
                    if side.pcurve.is_some() {
                        continue;
                    }
                    let Some(surface) = &side.surface else {
                        continue;
                    };
                    let Some(&surface_idx) = self.surface_ids.get(surface) else {
                        continue;
                    };
                    let Some([pcurve_handle]) = self
                        .incident_pcurves
                        .get(&(curve_idx, surface_idx))
                        .map(Vec::as_slice)
                    else {
                        continue;
                    };
                    let Some(Some(carrier_index)) = self.pcurve_arena_indices.get(*pcurve_handle)
                    else {
                        continue;
                    };
                    let Some(geometry) = ir
                        .geometry
                        .pcurves
                        .get(*carrier_index)
                        .map(|carrier| carrier.geometry.clone())
                        .filter(|geometry| !pcurve_holds_null_parameter(geometry))
                    else {
                        continue;
                    };
                    context.set_unmapped_pcurve(index, Some(geometry));
                }
            }
        }
    }

    /// Index one stream entities and complete their intersection supports and pcurves.
    pub(crate) fn complete_from_stream(
        &mut self,
        ir: &mut CadIr,
        starts: IntersectionEntityStarts,
    ) {
        let affected_curves = self.index_stream(ir, starts);
        self.complete_supports(ir, &affected_curves);
        self.complete_pcurves(ir, &affected_curves);
    }

    /// Complete incidence relations after every Parasolid stream has contributed
    /// its model entities. Stream-local completion cannot revisit a coedge whose
    /// edge, loop, or face arrived in a later stream.
    pub(crate) fn complete_from_model(&mut self, ir: &mut CadIr) {
        *self = Self::default();
        let affected_curves = self.index_stream(ir, IntersectionEntityStarts::default());
        self.complete_supports(ir, &affected_curves);
        self.complete_pcurves(ir, &affected_curves);
    }

    /// Index pcurves emitted after the recorded start ordinal.
    pub(crate) fn complete_new_pcurves_from_stream(&mut self, ir: &CadIr, start: usize) {
        self.index_new_pcurves(ir, start);
    }

    /// Re-index pcurves after a prune.
    pub(crate) fn reindex_pcurves_after_prune(&mut self, ir: &CadIr) {
        self.pcurve_arena_indices.fill(None);
        self.index_new_pcurves(ir, 0);
    }
}

/// Session-backed test entry point that completes intersection supports from edge incidence.
#[cfg(any(test, feature = "test-support"))]
pub fn complete_intersection_supports_from_edge_incidence(ir: &mut CadIr) {
    ({
        let mut index = IntersectionIncidenceIndex::default();
        let affected_curves = index.index_stream(ir, IntersectionEntityStarts::default());
        index.complete_supports(ir, &affected_curves);
    });
}

/// Session-backed test entry point for tolerant intersection pcurve completion.
#[cfg(test)]
pub(crate) fn complete_tolerant_intersection_pcurves_from_serialized_branches(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    serialized: &BTreeSet<(CurveId, SurfaceId, PcurveId)>,
    annotations: &mut AnnotationBuilder,
) {
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    complete_tolerant_intersection_pcurves_from_serialized_branches_with_budget(
        ctx,
        ir,
        serialized,
        annotations,
        &geometry_budget,
    );
}

#[cfg(test)]
fn complete_tolerant_intersection_pcurves_from_serialized_branches_with_budget(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    serialized: &BTreeSet<(CurveId, SurfaceId, PcurveId)>,
    annotations: &mut AnnotationBuilder,
    geometry_budget: &GeometryWorkBudget<'_>,
) {
    complete_tolerant_intersection_pcurves_from_serialized_branches_for_stream_with_budget(
        ctx,
        ir,
        serialized,
        0,
        0,
        annotations,
        geometry_budget,
    )
    .unwrap_or_else(|error| panic!("valid exactness fields: {error:?}"));
}

/// Complete tolerant intersection pcurves from serialized branches of one stream.
pub(crate) fn complete_tolerant_intersection_pcurves_from_serialized_branches_for_stream_with_budget(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    serialized: &BTreeSet<(CurveId, SurfaceId, PcurveId)>,
    coedge_start: usize,
    procedural_start: usize,
    annotations: &mut AnnotationBuilder,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    type FastMap<K, V> = std::collections::HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;
    if serialized.is_empty() {
        return Ok(());
    }
    let mut loop_faces = FastMap::default();
    for loop_ in &ir.geometry.loops {
        loop_faces.insert(&loop_.id, &loop_.face);
    }
    let mut face_surfaces = FastMap::default();
    for face in &ir.geometry.faces {
        face_surfaces.insert(&face.id, &face.surface);
    }
    let mut edge_curves = FastMap::default();
    for edge in &ir.geometry.edges {
        let Some(curve) = edge.curve() else {
            continue;
        };
        edge_curves.insert(&edge.id, curve);
    }
    let mut incident =
        FastMap::<(&CurveId, &SurfaceId), Vec<(&PcurveId, Option<[f64; 2]>)>>::default();
    for coedge in ir.geometry.coedges.iter().skip(coedge_start) {
        let Some(&curve) = edge_curves.get(&coedge.edge) else {
            continue;
        };
        let Some(&surface) = loop_faces
            .get(&coedge.owner_loop)
            .and_then(|face| face_surfaces.get(face))
        else {
            continue;
        };
        for use_ in &coedge.pcurves {
            let key = (curve.clone(), surface.clone(), use_.pcurve.clone());
            if !serialized.contains(&key) {
                continue;
            }
            let candidates = incident.entry((curve, surface)).or_default();
            let candidate = (
                &use_.pcurve,
                use_.parameter_range.map(
                    cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::endpoints,
                ),
            );
            if !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
    }

    let vertex_points = vertex_point_positions(ir);
    let replacements = {
        struct TolerantTask<'a> {
            procedural_id: &'a ProceduralCurveId,
            edge_id: &'a EdgeId,
            edge_reversed: bool,
            owner: &'a CurveId,
            supports: [&'a SurfaceId; 2],
            carriers: [&'a PcurveGeometry; 2],
            range: [f64; 2],
            endpoints: [Point3; 2],
            endpoint_tolerance: f64,
        }
        let edges_by_curve = edge_indices_by_curve(ir);
        let mut pcurves_by_id = FastMap::<&PcurveId, usize>::default();
        for (index, pcurve) in ir.geometry.pcurves.iter().enumerate() {
            pcurves_by_id.entry(&pcurve.id).or_insert(index);
        }
        let model_index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let owners = ir.geometry.procedural_curve_owners();
        let mut tasks = Vec::new();
        for procedural in ir.geometry.procedural_curves.iter().skip(procedural_start) {
            let Some(owner) = owners.get(procedural.id.as_str()) else {
                continue;
            };
            let ProceduralCurveDefinition::TolerantIntersection {
                construction: intersection,
                parameterization: None,
                ..
            } = procedural.definition()
            else {
                continue;
            };
            let supports = intersection.supports();
            let endpoints = intersection.endpoints();

            let Some(edge_indices) = edges_by_curve.get(owner) else {
                continue;
            };
            let [edge_index] = edge_indices.as_slice() else {
                continue;
            };
            let Some(edge) = ir.geometry.edges.get(*edge_index) else {
                continue;
            };
            let Some(endpoint_tolerance) =
                edge.tolerance.map(cadmpeg_ir::scalar::PositiveLength::get)
            else {
                continue;
            };
            let edge_reversed = match (
                edge.start().and_then(|vertex| vertex_points.get(vertex)),
                edge.end().and_then(|vertex| vertex_points.get(vertex)),
            ) {
                (Some(start), Some(end)) => {
                    let forward = Point3::distance(*start, endpoints[0].get())
                        <= endpoint_tolerance
                        && Point3::distance(*end, endpoints[1].get()) <= endpoint_tolerance;
                    let reversed = Point3::distance(*start, endpoints[1].get())
                        <= endpoint_tolerance
                        && Point3::distance(*end, endpoints[0].get()) <= endpoint_tolerance;
                    match (forward, reversed) {
                        (true, false) => false,
                        (false, true) => true,
                        (true, true) if edge.start() == edge.end() => false,
                        _ => continue,
                    }
                }
                _ => continue,
            };
            let candidates = [
                incident.get(&(owner, &supports[0])).map(Vec::as_slice),
                incident.get(&(owner, &supports[1])).map(Vec::as_slice),
            ];
            let [Some([(first_id, first_use_range)]), Some([(second_id, second_use_range)])] =
                candidates
            else {
                continue;
            };
            let carriers = [first_id, second_id].map(|id| {
                pcurves_by_id
                    .get(id)
                    .and_then(|index| ir.geometry.pcurves.get(*index))
            });
            let [Some(first), Some(second)] = carriers else {
                continue;
            };
            let ranges = [
                first_use_range
                    .or(first
                        .parameter_range()
                        .map(cadmpeg_ir::units::FiniteVector::get))
                    .or_else(|| pcurve_parameter_range(&first.geometry)),
                second_use_range
                    .or(second
                        .parameter_range()
                        .map(cadmpeg_ir::units::FiniteVector::get))
                    .or_else(|| pcurve_parameter_range(&second.geometry)),
            ];
            let [Some(first_range), Some(second_range)] = ranges else {
                continue;
            };
            if !first_range
                .iter()
                .zip(second_range)
                .all(|(first, second)| first.to_bits() == second.to_bits())
                || !first_range[0].is_finite()
                || !first_range[1].is_finite()
                || first_range[0] >= first_range[1]
            {
                continue;
            }
            if edge.param_range().is_some_and(|range| {
                !range
                    .iter()
                    .zip(first_range)
                    .all(|(existing, branch)| existing.to_bits() == branch.to_bits())
            }) {
                continue;
            }
            let Some(()) = first
                .fit_tolerance()
                .zip(second.fit_tolerance())
                .map(|(first, second)| first.get() + second.get())
                .filter(|bound| bound.is_finite() && *bound <= endpoint_tolerance)
                .map(|_| ())
            else {
                continue;
            };
            tasks.push(TolerantTask {
                procedural_id: &procedural.id,
                edge_id: &edge.id,
                edge_reversed,
                owner,
                supports: [&supports[0], &supports[1]],
                carriers: [&first.geometry, &second.geometry],
                range: first_range,
                endpoints: (*endpoints).map(cadmpeg_ir::units::FinitePoint3::get),
                endpoint_tolerance,
            });
        }
        let evaluate_task =
            |eval_ctx: &DecodeContext<'_>,
             task: &TolerantTask<'_>,
             budget: &GeometryWorkBudget<'_>|
             -> Result<[Option<PcurveGeometry>; 2], cadmpeg_core::CodecError> {
                let mut pcurves: [Option<PcurveGeometry>; 2] = [None, None];
                for (side, slot) in pcurves.iter_mut().enumerate() {
                    *slot = orient_tolerant_intersection_pcurve_with_index_and_budget(
                        eval_ctx,
                        &model_index,
                        &TolerantPcurveFit {
                            curve: task.owner,
                            support: task.supports[side],
                            pcurve: task.carriers[side],
                            range: task.range,
                            endpoints: task.endpoints,
                            tolerance: task.endpoint_tolerance,
                        },
                        budget,
                    )?;
                }
                Ok(pcurves)
            };
        let mut evaluated = Vec::new();
        if tasks.len() >= 8 && cadmpeg_core::parallelism() > 1 {
            attempt_in_order_conflict_aware(
                (geometry_budget.ctx, cadmpeg_core::parallelism()),
                &tasks,
                &mut BlendGrids::new(),
                || {
                    (!geometry_budget.exhausted())
                        .then(|| geometry_budget.frozen_blend_frame_cache())
                        .flatten()
                        .map(|frozen| (frozen, geometry_budget.remaining()))
                },
                (
                    |task: &TolerantTask<'_>| {
                        [
                            is_blend_surface(&model_index, task.supports[0])
                                .then_some(task.supports[0]),
                            is_blend_surface(&model_index, task.supports[1])
                                .then_some(task.supports[1]),
                        ]
                    },
                    |_, surface| {
                        geometry_budget
                            .blend_frame_cache()
                            .borrow()
                            .has_surface_warm(surface)
                    },
                ),
                |fork_ctx, (frozen, allowance), _, task| {
                    let work = GeometryWorkBudget::forked(fork_ctx, *allowance, frozen);
                    let pcurves = evaluate_task(fork_ctx, task, &work).ok()?;
                    Some((
                        pcurves,
                        work.consumed(),
                        work.exhausted(),
                        work.into_blend_frame_fork()?,
                    ))
                },
                |_, task, fork| {
                    let admitted = fork.filter(|fork| {
                        let (_, work, exhausted, blend_frames) = &fork.value;
                        !*exhausted
                            && !geometry_budget.exhausted()
                            && geometry_budget.remaining() >= *work
                            && geometry_budget.admits_blend_frame_fork(blend_frames)
                            && geometry_budget.ctx.commit_fork(fork)
                    });
                    match admitted {
                        Some(fork) => {
                            let (pcurves, work, _, blend_frames) = fork.value;
                            geometry_budget.absorb_blend_frame_fork(blend_frames);
                            let consumed = geometry_budget.consume_work(work);
                            debug_assert!(consumed.is_ok());
                            evaluated.push(pcurves);
                            Ok(TakeOutcome::Committed)
                        }
                        None => {
                            let pcurves = evaluate_task(ctx, task, geometry_budget)?;
                            evaluated.push(pcurves);
                            Ok(TakeOutcome::ReplayedSerial)
                        }
                    }
                },
            )?;
        } else {
            for task in &tasks {
                evaluated.push(evaluate_task(ctx, task, geometry_budget)?);
            }
        }
        let mut replacements = Vec::new();
        for (task, pcurves) in tasks.into_iter().zip(evaluated) {
            if let [Some(first), Some(second)] = pcurves {
                let Ok(parameterization) =
                    TolerantIntersectionParameterization::try_new([first, second], task.range)
                else {
                    continue;
                };

                replacements.push((
                    task.procedural_id.clone(),
                    task.edge_id.clone(),
                    task.edge_reversed,
                    parameterization,
                ));
            }
        }
        replacements
    };

    for (procedural_id, edge_id, edge_reversed, parameterization) in replacements {
        let Some(procedural) = ir
            .geometry
            .procedural_curves
            .iter_mut()
            .find(|procedural| procedural.id == procedural_id)
        else {
            continue;
        };
        let range = procedural.edit_definition(|definition| {
            let ProceduralCurveDefinition::TolerantIntersection {
                parameterization: slot,
                ..
            } = definition
            else {
                return None;
            };
            if slot.is_some() {
                return None;
            }
            let range = parameterization.parameter_range();
            *slot = Some(parameterization);
            Some(range)
        });
        let Some(range) = range else {
            continue;
        };
        if let Some(edge) = ir.geometry.edges.iter_mut().find(|edge| edge.id == edge_id) {
            if edge_reversed {
                if let Some(ends) = edge.ends.as_mut() {
                    std::mem::swap(&mut ends.start, &mut ends.end);
                }
            }
            edge.set_param_range(Some(cadmpeg_ir::topology::ParameterInterval::from(range)));
            annotations
                .derived(&edge.id, "param_range")
                .map_err(cadmpeg_core::CodecError::from)?;
        }
    }
    Ok(())
}

/// Session-backed test entry point for tolerant intersection pcurve orientation.
#[cfg(test)]
pub(crate) fn orient_tolerant_intersection_pcurve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    curve: &CurveId,
    (support, pcurve): (&SurfaceId, &PcurveGeometry),
    range: [f64; 2],
    endpoints: [Point3; 2],
    tolerance: f64,
) -> Result<Option<PcurveGeometry>, cadmpeg_core::CodecError> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    orient_tolerant_intersection_pcurve_with_index_and_budget(
        ctx,
        &index,
        &TolerantPcurveFit {
            curve,
            support,
            pcurve,
            range,
            endpoints,
            tolerance,
        },
        &geometry_budget,
    )
}

struct TolerantPcurveFit<'inputs> {
    curve: &'inputs CurveId,
    support: &'inputs SurfaceId,
    pcurve: &'inputs PcurveGeometry,
    range: [f64; 2],
    endpoints: [Point3; 2],
    tolerance: f64,
}

fn orient_tolerant_intersection_pcurve_with_index_and_budget(
    ctx: &DecodeContext<'_>,
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    tolerant_pcurve_fit: &TolerantPcurveFit<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<PcurveGeometry>, cadmpeg_core::CodecError> {
    let &TolerantPcurveFit {
        curve,
        support,
        pcurve,
        range,
        endpoints,
        tolerance,
    } = tolerant_pcurve_fit;

    let evaluate = |parameter| -> Result<Option<Point3>, cadmpeg_core::CodecError> {
        let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::pcurve_uv(ctx, pcurve, parameter),
        )?)?
        else {
            return Ok(None);
        };
        Ok(decoded_surface_point_inner_with_budget(
            index,
            support,
            uv.u,
            uv.v,
            0,
            geometry_budget,
        )?)
    };
    let (Some(first), Some(second)) = (evaluate(range[0])?, evaluate(range[1])?) else {
        return Ok(None);
    };
    let forward = Point3::distance(first, endpoints[0]) <= tolerance
        && Point3::distance(second, endpoints[1]) <= tolerance;
    let reversed = Point3::distance(first, endpoints[1]) <= tolerance
        && Point3::distance(second, endpoints[0]) <= tolerance;
    match (forward, reversed) {
        (true, false) => Ok(Some(pcurve.clone())),
        (false, true) => reverse_pcurve_over_range(ctx, pcurve, range),
        (true, true) => {
            let Some(reversed) = reverse_pcurve_over_range(ctx, pcurve, range)? else {
                return Ok(None);
            };
            // The two reflections agree on the endpoints, so the tangent of
            // the owning curve selects between them. A missing tangent, a
            // missing surface chart or a tie states no selection.
            let selected_forward = (|| -> Result<Option<bool>, cadmpeg_core::CodecError> {
                let Some(curve) = index.curves(curve.as_str(), cadmpeg_ir::index::StandardIndex)
                else {
                    return Ok(None);
                };
                let Some(curve_tangent) = finite_or_refusal(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                        .within_work_slice(geometry_budget, |admission| {
                            cadmpeg_ir::eval::decode::curve_tangent(
                                admission,
                                &curve.geometry,
                                range[0],
                            )
                        }),
                )?
                else {
                    return Ok(None);
                };
                let Some(curve_tangent) = curve_tangent.unit_nonzero() else {
                    return Ok(None);
                };
                let alignment =
                    |candidate: &PcurveGeometry| -> Result<Option<f64>, cadmpeg_core::CodecError> {
                        let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                            cadmpeg_ir::eval::decode::pcurve_uv(ctx, candidate, range[0]),
                        )?)?
                        else {
                            return Ok(None);
                        };
                        let Some(uv_tangent) =
                            finite_or_refusal(pcurve_tangent(ctx, candidate, range[0]))?
                        else {
                            return Ok(None);
                        };
                        let Some(partials) = finite_or_refusal(
                            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(
                                geometry_budget.ctx,
                            )
                            .within_work_slice(
                                geometry_budget,
                                |admission| {
                                    model_surface_partials_by_id(
                                        admission, index, support, uv.u, uv.v,
                                    )
                                },
                            ),
                        )?
                        else {
                            return Ok(None);
                        };
                        let tangent = FiniteVector3::new(Vector3::new(
                            uv_tangent.u * partials.du.x + uv_tangent.v * partials.dv.x,
                            uv_tangent.u * partials.du.y + uv_tangent.v * partials.dv.y,
                            uv_tangent.u * partials.du.z + uv_tangent.v * partials.dv.z,
                        ))
                        .and_then(FiniteVector3::unit_nonzero);
                        Ok(tangent.map(|tangent| curve_tangent.dot(tangent)))
                    };
                let (Some(forward_alignment), Some(reversed_alignment)) =
                    (alignment(pcurve)?, alignment(&reversed)?)
                else {
                    return Ok(None);
                };
                Ok(match (forward_alignment, reversed_alignment) {
                    (forward_alignment, reversed_alignment)
                        if forward_alignment > 0.0 && reversed_alignment <= 0.0 =>
                    {
                        Some(true)
                    }
                    (forward_alignment, reversed_alignment)
                        if reversed_alignment > 0.0 && forward_alignment <= 0.0 =>
                    {
                        Some(false)
                    }
                    _ => None,
                })
            })()?;
            Ok(match selected_forward {
                Some(true) => Some(pcurve.clone()),
                Some(false) => Some(reversed),
                None => None,
            })
        }
        _ => Ok(None),
    }
}

/// Copy pole rows in reverse order.
fn reversed_pole_rows<T: Copy>(rows: &[T]) -> Vec<T> {
    rows.iter().rev().copied().collect()
}

fn reflected_pcurve_knots(
    knots: &cadmpeg_ir::geometry::nurbs::KnotVector,
    lower: FiniteReal,
    upper: FiniteReal,
) -> Option<Vec<f64>> {
    knots
        .finite_knots()
        .rev()
        .map(|knot| cadmpeg_ir::math::reflect_parameter(knot, lower, upper).map(FiniteReal::get))
        .collect()
}

/// Reverse a pcurve over `[start, end]`. `Ok(None)` states a pcurve family the
/// reversal cannot carry; `Err` states a resource or carrier refusal.
fn reverse_pcurve_over_range(
    ctx: &DecodeContext<'_>,
    pcurve: &PcurveGeometry,
    [start, end]: [f64; 2],
) -> Result<Option<PcurveGeometry>, cadmpeg_core::CodecError> {
    let _depth = ctx.enter_nested("nx pcurve reversal")?;
    let reflection = start + end;
    let (Some(lower), Some(upper)) = (FiniteReal::new(start), FiniteReal::new(end)) else {
        return Ok(None);
    };
    if start >= end {
        return Ok(None);
    }
    match pcurve {
        PcurveGeometry::PolarNurbs { nurbs } => {
            let Some(reversed_knots) = reflected_pcurve_knots(nurbs.knots(), lower, upper) else {
                return Ok(None);
            };
            let poles = match nurbs.pole_rows() {
                PolarNurbsPoles::Polynomial { poles } => PolarNurbsPoles::Polynomial {
                    poles: reversed_pole_rows(poles),
                },
                PolarNurbsPoles::Rational { poles } => PolarNurbsPoles::Rational {
                    poles: reversed_pole_rows(poles),
                },
            };
            let reversed =
                PolarPcurveNurbs::new(nurbs.degree(), reversed_knots, poles, nurbs.periodic())?;
            Ok(Some(PcurveGeometry::PolarNurbs { nurbs: reversed }))
        }
        PcurveGeometry::Nurbs { nurbs } => {
            let Some(reversed_knots) = reflected_pcurve_knots(nurbs.knots(), lower, upper) else {
                return Ok(None);
            };
            let poles = match nurbs.pole_rows() {
                PcurveNurbsPoles::Polynomial { points } => PcurveNurbsPoles::Polynomial {
                    points: reversed_pole_rows(points),
                },
                PcurveNurbsPoles::Rational { points } => PcurveNurbsPoles::Rational {
                    points: reversed_pole_rows(points),
                },
            };
            let reversed =
                PcurveNurbs::new(nurbs.degree(), reversed_knots, poles, nurbs.periodic())?;
            Ok(Some(PcurveGeometry::Nurbs { nurbs: reversed }))
        }
        PcurveGeometry::Trimmed(trimmed_pcurve) => {
            let parameter_range = trimmed_pcurve.parameter_range();
            let same_sense = trimmed_pcurve.same_sense();
            let Some(basis) = reverse_pcurve_over_range(ctx, trimmed_pcurve.basis(), [start, end])?
            else {
                return Ok(None);
            };

            Ok(cadmpeg_ir::geometry::pcurve::TrimmedPcurve::try_new(
                parameter_range.endpoints(),
                same_sense,
                Box::new(basis),
            )
            .ok()
            .map(PcurveGeometry::Trimmed))
        }
        PcurveGeometry::Transformed(placed) => {
            let Some(reversed) = reverse_pcurve_over_range(ctx, placed.basis(), [start, end])?
            else {
                return Ok(None);
            };

            Ok(cadmpeg_ir::geometry::pcurve::PlacedPcurve::try_new(
                Box::new(reversed),
                *placed.transform(),
            )
            .ok()
            .map(PcurveGeometry::Transformed))
        }
        PcurveGeometry::Offset(offset_pcurve) => {
            let distance = offset_pcurve.distance().get();
            let Some(basis) = reverse_pcurve_over_range(ctx, offset_pcurve.basis(), [start, end])?
            else {
                return Ok(None);
            };

            Ok(
                cadmpeg_ir::geometry::pcurve::OffsetPcurve::try_new(-distance, Box::new(basis))
                    .ok()
                    .map(PcurveGeometry::Offset),
            )
        }
        PcurveGeometry::Parabola(_)
            if reflection != 0.0 && start.is_finite() && end.is_finite() && start < end =>
        {
            let (Ok(first), Ok(last), Ok(tangent)) = (
                cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
                    ctx, pcurve, end,
                ))?,
                cadmpeg_ir::eval::decode::outer_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
                    ctx, pcurve, start,
                ))?,
                cadmpeg_ir::eval::decode::outer_refusal(pcurve_tangent(ctx, pcurve, end))?,
            ) else {
                return Ok(None);
            };
            let derivative = Point2::new(-tangent.u, -tangent.v);
            let half_span = end * 0.5 - start * 0.5;
            let Some(middle) = FinitePoint2::new(Point2::new(
                first.u + half_span * derivative.u,
                first.v + half_span * derivative.v,
            )) else {
                return Ok(None);
            };
            let reversed = PcurveNurbs::from_lanes(
                2,
                vec![start, start, start, end, end, end],
                vec![first, middle, last],
                None,
                false,
            )?;
            Ok(Some(PcurveGeometry::Nurbs { nurbs: reversed }))
        }
        _ => Ok(reverse_analytic_pcurve_over_range(pcurve, [start, end])),
    }
}

/// Reverse a pcurve whose family states its reflection in closed form. `None`
/// states a family the reflection does not carry over `[start, end]`; no
/// analytic family builds a lane the carrier can refuse.
fn reverse_analytic_pcurve_over_range(
    pcurve: &PcurveGeometry,
    [start, end]: [f64; 2],
) -> Option<PcurveGeometry> {
    if let PcurveGeometry::Line(line) = pcurve {
        let origin = line.origin().as_raw();
        let direction = line.direction().as_raw();
        let reflected = cadmpeg_ir::transform::Transform::affine([
            [direction.u, direction.u, 0.0, origin.u],
            [direction.v, direction.v, 0.0, origin.v],
            [0.0; 4],
        ])?
        .apply_point(Point3::new(start, end, 0.0))?;
        return Some(PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(reflected.x, reflected.y),
                Point2::new(-direction.u, -direction.v),
            )
            .ok()?,
        ));
    }
    let finite_reflection = FiniteReal::new(start + end)?;
    let reflection = finite_reflection.get();
    let combine = |first: Point2, first_scale: f64, second: Point2, second_scale: f64| {
        let value = Point2::new(
            first_scale * first.u + second_scale * second.u,
            first_scale * first.v + second_scale * second.v,
        );
        value.is_finite().then_some(value)
    };
    let reverse_hyperbolic = |cosine: FinitePoint2, sine: FinitePoint2| {
        let component = |cosine, sine| {
            let (cosine_sinh, cosine_cosh) =
                cadmpeg_ir::math::scaled_sinh_cosh(cosine, finite_reflection).ok()?;
            let (cosine_sinh, cosine_cosh) = (cosine_sinh.get(), cosine_cosh.get());
            let (sine_sinh, sine_cosh) =
                cadmpeg_ir::math::scaled_sinh_cosh(sine, finite_reflection).ok()?;
            let (sine_sinh, sine_cosh) = (sine_sinh.get(), sine_cosh.get());
            Some((cosine_cosh + sine_sinh, -cosine_sinh - sine_cosh))
        };
        let [cosine_u, cosine_v] = cosine.coordinates();
        let [sine_u, sine_v] = sine.coordinates();
        let (cosine_u, sine_u) = component(cosine_u, sine_u)?;
        let (cosine_v, sine_v) = component(cosine_v, sine_v)?;
        Some((Point2::new(cosine_u, cosine_v), Point2::new(sine_u, sine_v)))
    };
    match pcurve {
        PcurveGeometry::PolarHarmonic(polar_harmonic_pcurve) => {
            let radial_center = polar_harmonic_pcurve.radial_center();
            let radial_cos = polar_harmonic_pcurve.radial_cos();
            let radial_sin = polar_harmonic_pcurve.radial_sin();
            let axial_origin = polar_harmonic_pcurve.axial_origin();
            let axial_cos = polar_harmonic_pcurve.axial_cos().get();
            let axial_sin = polar_harmonic_pcurve.axial_sin().get();
            let cosine = reflection.cos();
            let sine = reflection.sin();
            Some(PcurveGeometry::PolarHarmonic(
                cadmpeg_ir::geometry::pcurve::PolarHarmonicPcurve::try_new(
                    radial_center.get(),
                    Point2::new(
                        cosine * radial_cos.u + sine * radial_sin.u,
                        cosine * radial_cos.v + sine * radial_sin.v,
                    ),
                    Point2::new(
                        sine * radial_cos.u - cosine * radial_sin.u,
                        sine * radial_cos.v - cosine * radial_sin.v,
                    ),
                    axial_origin.get(),
                    cosine * axial_cos + sine * axial_sin,
                    sine * axial_cos - cosine * axial_sin,
                )
                .ok()?,
            ))
        }
        PcurveGeometry::Harmonic(harmonic_pcurve) => {
            let center = harmonic_pcurve.center();
            let source_cosine = harmonic_pcurve.cosine();
            let source_sine = harmonic_pcurve.sine();
            let cosine = reflection.cos();
            let sine = reflection.sin();
            Some(PcurveGeometry::Harmonic(
                cadmpeg_ir::geometry::pcurve::HarmonicPcurve::try_new(
                    center.get(),
                    combine(source_cosine.get(), cosine, source_sine.get(), sine)?,
                    combine(source_cosine.get(), sine, source_sine.get(), -cosine)?,
                )
                .ok()?,
            ))
        }
        PcurveGeometry::Hyperbolic(hyperbolic_pcurve) => {
            let center = hyperbolic_pcurve.center().get();
            let (cosine, sine) =
                reverse_hyperbolic(*hyperbolic_pcurve.cosine(), *hyperbolic_pcurve.sine())?;
            Some(PcurveGeometry::Hyperbolic(
                cadmpeg_ir::geometry::pcurve::HyperbolicPcurve::try_new(center, cosine, sine)
                    .ok()?,
            ))
        }
        PcurveGeometry::SphericalGreatCircle(spherical_great_circle_pcurve) => {
            spherical_great_circle_pcurve
                .reflected(reflection)
                .map(PcurveGeometry::SphericalGreatCircle)
        }
        PcurveGeometry::Circle(circle_pcurve) => {
            let center = circle_pcurve.center();
            let x_axis = circle_pcurve.x_axis();
            let y_axis = circle_pcurve.y_axis();
            let radius = circle_pcurve.radius();
            let cosine = reflection.cos();
            let sine = reflection.sin();
            let reversed_x = Point2::new(
                cosine * x_axis.u + sine * y_axis.u,
                cosine * x_axis.v + sine * y_axis.v,
            );
            let reversed_y = Point2::new(
                sine * x_axis.u - cosine * y_axis.u,
                sine * x_axis.v - cosine * y_axis.v,
            );
            [reversed_x.u, reversed_x.v, reversed_y.u, reversed_y.v]
                .into_iter()
                .all(f64::is_finite)
                .then_some(PcurveGeometry::Circle(
                    cadmpeg_ir::geometry::pcurve::CirclePcurve::try_new(
                        center.get(),
                        reversed_x,
                        reversed_y,
                        radius.get(),
                    )
                    .ok()?,
                ))
        }
        PcurveGeometry::Ellipse(ellipse_pcurve) if { reflection == 0.0 } => Some(
            PcurveGeometry::Ellipse(ellipse_pcurve.reversed_about_zero()),
        ),
        PcurveGeometry::Ellipse(ellipse_pcurve) => {
            let center = ellipse_pcurve.center();
            let x_axis = ellipse_pcurve.x_axis();
            let y_axis = ellipse_pcurve.y_axis();
            let major_radius = ellipse_pcurve.major_radius();
            let minor_radius = ellipse_pcurve.minor_radius();
            let cosine = reflection.cos();
            let sine = reflection.sin();
            Some(PcurveGeometry::Harmonic(
                cadmpeg_ir::geometry::pcurve::HarmonicPcurve::try_new(
                    center.get(),
                    combine(
                        x_axis.get(),
                        major_radius.get() * cosine,
                        y_axis.get(),
                        minor_radius.get() * sine,
                    )?,
                    combine(
                        x_axis.get(),
                        major_radius.get() * sine,
                        y_axis.get(),
                        -minor_radius.get() * cosine,
                    )?,
                )
                .ok()?,
            ))
        }
        PcurveGeometry::Parabola(parabola_pcurve) if { reflection == 0.0 } => Some(
            PcurveGeometry::Parabola(parabola_pcurve.reversed_about_zero()),
        ),
        PcurveGeometry::Hyperbola(hyperbola_pcurve) if { reflection == 0.0 } => Some(
            PcurveGeometry::Hyperbola(hyperbola_pcurve.reversed_about_zero()),
        ),
        PcurveGeometry::Hyperbola(hyperbola_pcurve) => {
            let center = hyperbola_pcurve.center().get();
            let x_axis = hyperbola_pcurve.x_axis();
            let y_axis = hyperbola_pcurve.y_axis();
            let major_radius = hyperbola_pcurve.major_radius().get();
            let minor_radius = hyperbola_pcurve.minor_radius().get();
            // The scaled axes are raw products, admitted where they are
            // formed.
            let (cosine, sine) = reverse_hyperbolic(
                FinitePoint2::new(Point2::new(
                    x_axis.u * major_radius,
                    x_axis.v * major_radius,
                ))?,
                FinitePoint2::new(Point2::new(
                    y_axis.u * minor_radius,
                    y_axis.v * minor_radius,
                ))?,
            )?;
            Some(PcurveGeometry::Hyperbolic(
                cadmpeg_ir::geometry::pcurve::HyperbolicPcurve::try_new(center, cosine, sine)
                    .ok()?,
            ))
        }
        _ => None,
    }
}

/// Session-backes test entry point for opposite-chart pcurve completion.
#[cfg(any(test, feature = "test-support"))]
pub fn complete_intersection_pcurves_from_opposite_charts(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
) -> Result<(), cadmpeg_core::CodecError> {
    let transfer_budget = new_transfer_budget();
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    let raises = CompletionLedger::default();
    complete_intersection_pcurves_from_opposite_charts_with_budget(
        ir,
        (0, &raises),
        &transfer_budget,
        &geometry_budget,
    )
}

/// One completed opposite-chart transfer: the procedural curve's index, the
/// intersection side the transfer completes, the transferred pcurve, its fit
/// tolerance, whether the owning curve is cache backed, and whether the
/// transfer replaces a chart-completed pcurve that misses the edge vertices.
type OppositeChartReplacement = (
    usize,
    usize,
    PcurveGeometry,
    cadmpeg_ir::geometry::legacy_cache::FitTolerance,
    bool,
    bool,
);

/// The vertex positions of one edge, their allowance, and the fit tolerance
/// the edge contract admits.
type LaneEdgeContract = ([Point3; 2], f64, Option<f64>);

/// The vertex contract of the one edge a lane's owner curve carries and the
/// fit tolerance that contract admits.
fn lane_edge_contract(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    ir: &CadIr,
    owner: &CurveId,
    edges_by_curve: &BTreeMap<CurveId, Vec<usize>>,
    fit_tolerance: Option<f64>,
) -> Result<Option<LaneEdgeContract>, cadmpeg_core::decode::ResourceLimit> {
    let Some([edge_index]) = edges_by_curve.get(owner).map(Vec::as_slice) else {
        return Ok(None);
    };
    let Some(edge) = ir.geometry.edges.get(*edge_index) else {
        return Ok(None);
    };
    let Some((endpoints, allowance)) = pcurve_edge_endpoint_contract_with_index(index, &edge.id)?
    else {
        return Ok(None);
    };
    let fit_tolerance =
        fit_tolerance.or_else(|| edge.tolerance.map(cadmpeg_ir::scalar::PositiveLength::get));
    Ok(Some((endpoints, allowance, fit_tolerance)))
}

/// Whether `pcurve` on `surface` reaches the vertices of `contract`.
fn pcurve_reaches_lane_edge(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    pcurve: &PcurveGeometry,
    contract: LaneEdgeContract,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let (endpoints, allowance, fit_tolerance) = contract;
    Ok(pcurve_surface_endpoints_with_index_and_budget(
        index,
        surface,
        pcurve,
        None,
        geometry_budget,
    )?
    .is_some_and(|reached| {
        pcurve_matches_edge_endpoint_contract(reached, endpoints, allowance, fit_tolerance)
    }))
}

/// One complete lane whose chart-completed pcurve may miss its edge
/// vertices: its support context, its edge contract, and the sides chart
/// completion derived.
struct RepairProbe<'a> {
    context: &'a cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext,
    contract: LaneEdgeContract,
    completed: [bool; 2],
}

/// The [`edge_vertex_repair_side`] of each of `probes`, in order, with
/// [`attempt_in_order`]. A fork attempt is taken only where `geometry_budget`
/// holds its work and answers the blend-frame certificates it read as it
/// would after the probes before it.
fn edge_vertex_repair_sides(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    probes: &[RepairProbe<'_>],
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Vec<Option<usize>>, cadmpeg_core::CodecError> {
    let mut sides = Vec::new();
    let projections = Projections::current();
    attempt_in_order_conflict_aware(
        (geometry_budget.ctx, cadmpeg_core::parallelism()),
        probes,
        &mut BlendGrids::new(),
        || {
            (!geometry_budget.exhausted())
                .then(|| geometry_budget.frozen_blend_frame_cache())
                .flatten()
                .map(|frozen| (frozen, geometry_budget.remaining()))
        },
        (
            |probe: &RepairProbe<'_>| {
                [
                    probe.context.sides()[0]
                        .surface
                        .as_ref()
                        .filter(|surface| is_blend_surface(index, surface)),
                    probe.context.sides()[1]
                        .surface
                        .as_ref()
                        .filter(|surface| is_blend_surface(index, surface)),
                ]
            },
            |_, surface| {
                geometry_budget
                    .blend_frame_cache()
                    .borrow()
                    .has_surface_warm(surface)
            },
        ),
        |ctx, (frozen, allowance), _, probe| {
            let work = GeometryWorkBudget::forked(ctx, *allowance, frozen);
            let side = Projections::scoped(projections.as_ref(), || {
                edge_vertex_repair_side(index, probe, &work)
            })
            .ok()?;
            Some((
                side,
                work.consumed(),
                work.exhausted(),
                work.into_blend_frame_fork()?,
            ))
        },
        |_, probe, fork| {
            let admitted = fork.filter(|fork| {
                let (_, work, exhausted, blend_frames) = &fork.value;
                !*exhausted
                    && !geometry_budget.exhausted()
                    && geometry_budget.remaining() >= *work
                    && geometry_budget.admits_blend_frame_fork(blend_frames)
                    && geometry_budget.ctx.commit_fork(fork)
            });
            match admitted {
                Some(fork) => {
                    let (side, work, _, blend_frames) = fork.value;
                    geometry_budget.absorb_blend_frame_fork(blend_frames);
                    let consumed = geometry_budget.consume_work(work);
                    debug_assert!(consumed.is_ok());
                    sides.push(side);
                    Ok(TakeOutcome::Committed)
                }
                None => {
                    let side = edge_vertex_repair_side(index, probe, geometry_budget)?;
                    sides.push(side);
                    Ok(TakeOutcome::ReplayedSerial)
                }
            }
        },
    )?;
    Ok(sides)
}

/// The side of a complete lane whose chart-completed pcurve misses the edge
/// vertices while the opposite pcurve reaches them.
fn edge_vertex_repair_side(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    probe: &RepairProbe<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<usize>, cadmpeg_core::decode::ResourceLimit> {
    let &RepairProbe {
        context,
        contract,
        completed,
    } = probe;
    for (side, completed) in completed.into_iter().enumerate() {
        if !completed {
            continue;
        }
        let reaches = |side: usize| -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
            let support = &context.sides()[side];
            let (Some(surface), Some(pcurve)) = (&support.surface, &support.pcurve) else {
                return Ok(false);
            };
            pcurve_reaches_lane_edge(index, surface, &pcurve.geometry, contract, geometry_budget)
        };
        if !reaches(side)? && reaches(1 - side)? {
            return Ok(Some(side));
        }
    }
    Ok(None)
}

/// Complete intersection pcurves by transfer from opposite charts within the budgets.
///
/// Each candidate takes the whole geometry slice
/// `MAX_TRANSFER_LANE_GEOMETRY_WORK` from a phase budget of one slice per
/// candidate, so its outcome does not depend on the work earlier candidates
/// or other phases consumed.
/// `scope` holds the first procedural curve of the current stream and the
/// sink of the cache fit tolerances the completed lanes require.
pub fn complete_intersection_pcurves_from_opposite_charts_with_budget(
    ir: &mut CadIr,
    scope: (usize, &CompletionLedger),
    transfer_budget: &TransferBudget<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    complete_intersection_pcurves_from_opposite_charts_with_budget_and_workers(
        ir,
        scope,
        transfer_budget,
        geometry_budget,
        cadmpeg_core::parallelism(),
    )
}

/// Complete intersection pcurves from opposite charts using at most `workers`
/// threads.
pub(crate) fn complete_intersection_pcurves_from_opposite_charts_with_budget_and_workers(
    ir: &mut CadIr,
    scope: (usize, &CompletionLedger),
    transfer_budget: &TransferBudget<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
    workers: usize,
) -> Result<(), cadmpeg_core::CodecError> {
    let (procedural_start, ledger) = scope;
    let mut edge_tolerances = BTreeMap::<CurveId, f64>::new();
    for edge in &ir.geometry.edges {
        let (Some(curve), Some(tolerance)) = (
            edge.curve(),
            edge.tolerance.map(cadmpeg_ir::scalar::PositiveLength::get),
        ) else {
            continue;
        };
        let curve_key = curve.clone();

        edge_tolerances
            .entry(curve_key)
            .and_modify(|current| *current = current.min(tolerance))
            .or_insert(tolerance);
    }
    let model_index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let mut edges_by_curve = None;
    let owners = ir.geometry.procedural_curve_owners();
    let mut lanes = Vec::new();
    let mut probes = Vec::new();
    for (procedural_index, procedural) in ir
        .geometry
        .procedural_curves
        .iter()
        .enumerate()
        .skip(procedural_start)
    {
        let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
        else {
            continue;
        };
        let missing = context.sides().each_ref().map(|side| side.pcurve.is_none());
        if transfer_budget_exhausted(transfer_budget) {
            continue;
        }
        let target = match missing {
            [true, false] => Ok(0),
            [false, true] => Ok(1),
            [false, false] => {
                let completed = [0, 1].map(|side| ledger.chart_completed(&procedural.id, side));
                if completed == [false, false] {
                    continue;
                }
                let Some(owner) = owners.get(procedural.id.as_str()) else {
                    continue;
                };
                let Some(contract) = lane_edge_contract(
                    &model_index,
                    ir,
                    owner,
                    edges_by_curve.get_or_insert_with(|| edge_indices_by_curve(ir)),
                    ledger
                        .effective(procedural)
                        .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
                )?
                else {
                    continue;
                };
                probes.push(RepairProbe {
                    context,
                    contract,
                    completed,
                });
                Err(probes.len() - 1)
            }
            [true, true] => continue,
        };
        lanes.push((procedural_index, procedural, context, target));
    }
    let repair_sides = edge_vertex_repair_sides(&model_index, &probes, geometry_budget)?;
    let mut candidates = Vec::new();
    for (procedural_index, procedural, context, target) in lanes {
        let (target, repair) = match target {
            Ok(target) => (target, false),
            Err(probe) => match repair_sides.get(probe).copied().flatten() {
                Some(side) => (side, true),
                None => continue,
            },
        };
        let source = 1 - target;
        let (Some(source_surface), Some(target_surface)) = (
            context.sides()[source].surface.as_ref(),
            context.sides()[target].surface.as_ref(),
        ) else {
            continue;
        };
        let priority = opposite_chart_transfer_priority(
            &model_index,
            source_surface,
            target_surface,
            geometry_budget.ctx,
        )?;
        candidates.push((priority, &procedural.id, procedural_index, (target, repair)));
    }
    candidates.sort_by(|first, second| {
        first
            .0
            .cmp(&second.0)
            .then_with(|| first.1.as_str().cmp(second.1.as_str()))
            .then_with(|| first.2.cmp(&second.2))
    });
    // The phase holds one whole slice for each candidate, so the candidates
    // that run do not depend on the stream order or on other phases.
    let phase_budget = candidates
        .len()
        .checked_mul(MAX_TRANSFER_LANE_GEOMETRY_WORK)
        .map(|limit| geometry_budget.phase(limit));
    let geometry_budget = phase_budget.as_ref().unwrap_or(geometry_budget);
    let tasks: Vec<TransferTask<'_>> = candidates
        .into_iter()
        .map(
            |(_, procedural_id, procedural_index, (target, repair))| TransferTask {
                procedural_id,
                procedural_index,
                target,
                repair,
                owner: owners.get(procedural_id.as_str()),
                effective: ir
                    .geometry
                    .procedural_curves
                    .get(procedural_index)
                    .and_then(|procedural| ledger.effective(procedural))
                    .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
            },
        )
        .collect();
    let phase = TransferPhase {
        ir,
        index: &model_index,
        edge_tolerances: &edge_tolerances,
        edges_by_curve: edges_by_curve.as_ref(),
    };
    let mut replacements = Vec::new();
    complete_transfer_tasks(
        &phase,
        &tasks,
        (transfer_budget, geometry_budget),
        workers,
        &mut TransferSinks {
            ledger,
            blend_contacts: BTreeMap::new(),
            replacements: &mut replacements,
        },
    )?;
    drop(tasks);
    drop(model_index);
    for (procedural_index, side, pcurve, tolerance, cache_backed, repair) in replacements {
        let Some(procedural) = ir.geometry.procedural_curves.get_mut(procedural_index) else {
            continue;
        };
        let completed = procedural.edit_definition(|definition| {
            let ProceduralCurveDefinition::Intersection { context, .. } = definition else {
                return false;
            };
            if repair || context.sides()[side].pcurve.is_none() {
                context.set_unmapped_pcurve(side, Some(pcurve));
                true
            } else {
                false
            }
        });
        if completed {
            ledger.note_transferred(&procedural.id, side);
        }
        if completed && cache_backed {
            ledger.require(&procedural.id, tolerance);
        }
    }
    Ok(())
}

/// The model inputs every opposite-chart transfer candidate of one stream
/// reads.
struct TransferPhase<'p, 'a> {
    ir: &'a CadIr,
    index: &'p cadmpeg_ir::index::ModelIndex<'a>,
    edge_tolerances: &'p BTreeMap<CurveId, f64>,
    edges_by_curve: Option<&'p BTreeMap<CurveId, Vec<usize>>>,
}

/// One opposite-chart transfer candidate: the chart side it completes,
/// whether it replaces a completed chart, the owner curve, and the
/// effective cache fit tolerance of its procedural curve.
struct TransferTask<'a> {
    procedural_id: &'a ProceduralCurveId,
    procedural_index: usize,
    target: usize,
    repair: bool,
    owner: Option<&'a CurveId>,
    effective: Option<f64>,
}

/// Where the transfer candidates of one stream leave their outcomes.
struct TransferSinks<'s, 'a> {
    ledger: &'s CompletionLedger,
    blend_contacts: BTreeMap<(&'a SurfaceId, &'a SurfaceId), Option<BlendTransferContact<'a>>>,
    replacements: &'s mut Vec<OppositeChartReplacement>,
}

/// The outcome of one transfer candidate on a fork, with the work it
/// consumed and the blend-frame certificates and blend grids it read.
struct SpeculativeTransfer {
    replacement: Option<OppositeChartReplacement>,
    geometry_work: usize,
    geometry_exhausted: bool,
    transfer_work: usize,
    transfer_exhausted: bool,
    blend_frames: super::blend::BlendSurfaceFrameCache,
    grid_reads: Vec<(SurfaceId, bool)>,
    built_grids: BlendGrids,
}

/// Attempt the transfer `tasks` in order with [`attempt_in_order_conflict_aware`].
/// A fork attempt is taken only where the phase admits its slice, holds its
/// transfer work, and answers the blend-frame certificates and blend grids
/// it read as it would after the attempts before it.
fn complete_transfer_tasks<'a>(
    phase: &TransferPhase<'_, 'a>,
    tasks: &[TransferTask<'a>],
    (transfer_budget, geometry_budget): (&TransferBudget<'_>, &GeometryWorkBudget<'_>),
    workers: usize,
    sinks: &mut TransferSinks<'_, 'a>,
) -> Result<(), cadmpeg_core::CodecError> {
    let slice = geometry_budget.slice_limit(MAX_TRANSFER_LANE_GEOMETRY_WORK);
    let projections = Projections::current();
    let workers = workers.max(1);
    attempt_in_order_conflict_aware(
        (geometry_budget.ctx, workers),
        tasks,
        &mut BlendGrids::new(),
        || {
            (!transfer_budget_exhausted(transfer_budget) && geometry_budget.remaining() >= slice)
                .then(|| geometry_budget.frozen_blend_frame_cache())
                .flatten()
                .map(|frozen| (frozen, transfer_budget.remaining()))
        },
        (
            |task: &TransferTask<'a>| {
                let Some(ProceduralCurveDefinition::Intersection { context, .. }) = phase
                    .ir
                    .geometry
                    .procedural_curves
                    .get(task.procedural_index)
                    .map(cadmpeg_ir::geometry::ProceduralCurve::definition)
                else {
                    return [None, None];
                };
                let target = task.target;
                let source = 1 - target;
                [
                    context.sides()[source]
                        .surface
                        .as_ref()
                        .filter(|surface| is_blend_surface(phase.index, surface)),
                    context.sides()[target]
                        .surface
                        .as_ref()
                        .filter(|surface| is_blend_surface(phase.index, surface)),
                ]
            },
            |grids, surface| {
                grids.contains_key(surface)
                    || geometry_budget
                        .blend_frame_cache()
                        .borrow()
                        .has_surface_warm(surface)
            },
        ),
        |ctx, (frozen, transfer_allowance), grids, task| {
            let transfer = WorkBudget::new(*transfer_allowance);
            let lane = GeometryWorkBudget::forked(ctx, slice, frozen);
            let mut lane_grids = LaneGrids::new(grids);
            let replacement = Projections::scoped(projections.as_ref(), || {
                transfer_opposite_chart(
                    phase,
                    task,
                    &mut |source, target| blend_transfer_contact(phase.index, source, target, ctx),
                    (&transfer, &lane),
                    &mut lane_grids,
                )
            })
            .ok()?;
            let (built, reads) = lane_grids.into_parts();
            Some(SpeculativeTransfer {
                replacement,
                geometry_work: lane.consumed(),
                geometry_exhausted: lane.exhausted(),
                transfer_work: transfer.consumed(),
                transfer_exhausted: transfer.exhausted(),
                blend_frames: lane.into_blend_frame_fork()?,
                grid_reads: reads,
                built_grids: built,
            })
        },
        |grids, task, fork| {
            let admitted = fork.filter(|fork| {
                let transfer = &fork.value;
                !transfer.transfer_exhausted
                    && !transfer_budget_exhausted(transfer_budget)
                    && transfer_budget.remaining() >= transfer.transfer_work
                    && geometry_budget.remaining() >= slice
                    && geometry_budget.admits_blend_frame_fork(&transfer.blend_frames)
                    && transfer
                        .grid_reads
                        .iter()
                        .all(|(surface, present)| grids.contains_key(surface) == *present)
                    && geometry_budget.ctx.commit_fork(fork)
            });
            let Some(fork) = admitted else {
                complete_transfer_task(
                    phase,
                    task,
                    (transfer_budget, geometry_budget),
                    grids,
                    sinks,
                )?;
                return Ok(TakeOutcome::ReplayedSerial);
            };
            let transfer = fork.value;
            if transfer.transfer_work > 0 {
                let charged = transfer_budget.charge_by(transfer.transfer_work);
                debug_assert!(charged);
            }
            geometry_budget.absorb_blend_frame_fork(transfer.blend_frames);
            grids.extend(transfer.built_grids);
            let consumed = geometry_budget.consume_work(transfer.geometry_work).is_ok();
            commit_transfer(
                task,
                transfer.replacement,
                consumed,
                transfer.geometry_exhausted,
                transfer_budget,
                sinks,
            );
            Ok(TakeOutcome::Committed)
        },
    )
}

/// Attempt one transfer candidate in the phase.
fn complete_transfer_task<'a>(
    phase: &TransferPhase<'_, 'a>,
    task: &TransferTask<'a>,
    (transfer_budget, geometry_budget): (&TransferBudget<'_>, &GeometryWorkBudget<'_>),
    grids: &mut BlendGrids,
    sinks: &mut TransferSinks<'_, 'a>,
) -> Result<(), cadmpeg_core::CodecError> {
    let Some(candidate_geometry_budget) =
        geometry_budget.lane_slice(MAX_TRANSFER_LANE_GEOMETRY_WORK)
    else {
        sinks
            .ledger
            .note_attempt(task.procedural_id, task.target, LaneAttemptStop::Budget);
        return Ok(());
    };
    let mut lane_grids = LaneGrids::new(grids);
    let blend_contacts = &mut sinks.blend_contacts;
    let ctx = geometry_budget.ctx;
    let replacement = transfer_opposite_chart(
        phase,
        task,
        &mut |source, target| match blend_contacts.entry((source, target)) {
            std::collections::btree_map::Entry::Occupied(entry) => Ok(*entry.get()),
            std::collections::btree_map::Entry::Vacant(entry) => {
                Ok(*entry.insert(blend_transfer_contact(phase.index, source, target, ctx)?))
            }
        },
        (transfer_budget, &candidate_geometry_budget),
        &mut lane_grids,
    )?;
    grids.extend(lane_grids.into_parts().0);
    // The candidate's completed replacement is admitted only when its
    // work fits the shared geometry slice; otherwise it stays incomplete.
    let consumed = geometry_budget
        .consume_child(&candidate_geometry_budget)
        .is_ok();
    commit_transfer(
        task,
        replacement,
        consumed,
        candidate_geometry_budget.exhausted(),
        transfer_budget,
        sinks,
    );
    Ok(())
}

/// Record the outcome of one transfer candidate whose work the phase
/// `consumed` or refused.
fn commit_transfer(
    task: &TransferTask<'_>,
    replacement: Option<OppositeChartReplacement>,
    consumed: bool,
    geometry_exhausted: bool,
    transfer_budget: &TransferBudget<'_>,
    sinks: &mut TransferSinks<'_, '_>,
) {
    let stop = match (consumed, replacement) {
        (false, _) => LaneAttemptStop::Budget,
        (true, Some(replacement)) => {
            sinks.replacements.push(replacement);
            return;
        }
        (true, None) if geometry_exhausted || transfer_budget_exhausted(transfer_budget) => {
            LaneAttemptStop::Budget
        }
        (true, None) => LaneAttemptStop::Geometry(crate::xt::issue::LaneGeometryFailure::Route),
    };
    sinks
        .ledger
        .note_attempt(task.procedural_id, task.target, stop);
}

/// Transfer the source chart of one candidate onto its target surface.
fn transfer_opposite_chart<'a>(
    phase: &TransferPhase<'_, 'a>,
    task: &TransferTask<'a>,
    blend_contact: &mut dyn FnMut(
        &'a SurfaceId,
        &'a SurfaceId,
    ) -> Result<
        Option<BlendTransferContact<'a>>,
        cadmpeg_core::decode::ResourceLimit,
    >,
    (transfer_budget, geometry_budget): (&TransferBudget<'_>, &GeometryWorkBudget<'_>),
    grids: &mut LaneGrids<'_>,
) -> Result<Option<OppositeChartReplacement>, cadmpeg_core::CodecError> {
    let index = phase.index;
    let Some(procedural) = phase
        .ir
        .geometry
        .procedural_curves
        .get(task.procedural_index)
    else {
        return Ok(None);
    };
    let Some(owner) = task.owner else {
        return Ok(None);
    };
    let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition() else {
        return Ok(None);
    };
    if transfer_budget_exhausted(transfer_budget) {
        return Ok(None);
    }
    let target = task.target;
    let source = 1 - target;
    let [Some(source_surface), Some(target_surface)] =
        [source, target].map(|side| context.sides()[side].surface.as_ref())
    else {
        return Ok(None);
    };
    let Some(source_pcurve) = context.sides()[source].pcurve.as_ref() else {
        return Ok(None);
    };
    let Some(tolerance) = procedural
        .cache_fit_tolerance()
        .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get)
        .or_else(|| phase.edge_tolerances.get(owner).copied())
    else {
        return Ok(None);
    };
    let tolerance = blend_spine_cache_fit_tolerance_with_index(index, target_surface, tolerance);
    let contact = blend_contact(source_surface, target_surface)?;
    let Some(pcurve) = transfer_intersection_pcurve_with_contact_and_budget(
        index,
        &PcurveTransfer {
            curve: owner,
            source_surface,
            source_pcurve: &source_pcurve.geometry,
            target_surface,
            parameter_range: context.parameter_range().endpoints(),
            tolerance,
        },
        contact,
        transfer_budget,
        geometry_budget,
        grids,
    )?
    else {
        return Ok(None);
    };
    let Ok(fit_tolerance) = cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(tolerance)
    else {
        return Ok(None);
    };
    if task.repair {
        let Some(edges_by_curve) = phase.edges_by_curve else {
            return Ok(None);
        };
        let Some(contract) = lane_edge_contract(
            index,
            phase.ir,
            owner,
            edges_by_curve,
            Some(
                task.effective
                    .map_or(tolerance, |cache| cache.max(tolerance)),
            ),
        )?
        else {
            return Ok(None);
        };
        if !pcurve_reaches_lane_edge(index, target_surface, &pcurve, contract, geometry_budget)? {
            return Ok(None);
        }
    }
    Ok(Some((
        task.procedural_index,
        target,
        pcurve,
        fit_tolerance,
        curve_is_cache_backed_with_index(index, owner),
        task.repair,
    )))
}

/// Raise the cache fit tolerance of each completed intersection lane whose
/// pcurve ends miss the curve ends by more than the serialized tolerance to
/// the lane's effective tolerance.
///
/// A cache whose completed pcurves reach the curve ends keeps its serialized
/// tolerance, so a transmit round trip states the same chart tolerance.
///
/// Each lane checks its ends within a slice of
/// [`MAX_CACHE_RAISE_CHECK_LANE_GEOMETRY_WORK`]. A lane whose check stops at
/// its slice takes its effective tolerance. Returns the number of those
/// lanes.
/// Check completed intersection lanes concurrently under `workers`, then
/// require elevated cache fit tolerances on lanes whose pcurves do not yet
/// reach their owner's ends within the serialized cache tolerance.
///
/// # Errors
///
/// Returns [`cadmpeg_core::CodecError`] when a bounded evaluation refuses to
/// continue or a parameterized cache cannot carry a fit tolerance.
pub(crate) fn raise_cache_tolerances_for_completed_lanes_with_workers(
    ir: &mut CadIr,
    ledger: &CompletionLedger,
    geometry_budget: &GeometryWorkBudget<'_>,
    workers: usize,
) -> Result<usize, cadmpeg_core::CodecError> {
    raise_cache_tolerances_within_lane_work_with_workers(
        ir,
        ledger,
        geometry_budget,
        MAX_CACHE_RAISE_CHECK_LANE_GEOMETRY_WORK,
        workers,
    )
}

/// Geometry work one completed intersection lane spends to check that its
/// pcurve ends reach the curve ends within the serialized cache tolerance.
// resource-cap: MAX_CACHE_RAISE_CHECK_LANE_GEOMETRY_WORK = 4
pub(crate) const MAX_CACHE_RAISE_CHECK_LANE_GEOMETRY_WORK: usize = 1 << 22;

fn check_cache_raise_lane(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    owner: &CurveId,
    context: &cadmpeg_ir::geometry::intersection_curves::IntcurveSupportContext,
    serialized: f64,
    lane_budget: &GeometryWorkBudget<'_>,
) -> Result<(bool, bool), cadmpeg_core::CodecError> {
    let range = context.parameter_range().endpoints();
    let mut curve_ends = [None, None];
    for (end, parameter) in curve_ends.iter_mut().zip(range) {
        *end = finite_or_refusal(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(lane_budget.ctx)
                .within_work_slice(lane_budget, |admission| {
                    model_curve_point_by_id(admission, index, owner, parameter)
                }),
        )?
        .map(cadmpeg_ir::units::FinitePoint3::get);
    }
    let mut reaches = true;
    for support in context.sides() {
        let (Some(surface), Some(pcurve)) = (&support.surface, &support.pcurve) else {
            continue;
        };
        if pcurve_holds_null_parameter(&pcurve.geometry) {
            continue;
        }
        let ends = pcurve_surface_endpoints_with_index_and_budget(
            index,
            surface,
            &pcurve.geometry,
            None,
            lane_budget,
        )?;
        reaches &= match (ends, curve_ends) {
            (Some(ends), [Some(start), Some(end)]) => {
                pcurve_matches_edge_endpoint_contract(ends, [start, end], serialized, None)
            }
            _ => false,
        };
    }
    Ok((reaches, !reaches && lane_budget.exhausted()))
}

#[cfg(test)]
fn raise_cache_tolerances_within_lane_work(
    ir: &mut CadIr,
    ledger: &CompletionLedger,
    geometry_budget: &GeometryWorkBudget<'_>,
    lane_work: usize,
) -> Result<usize, cadmpeg_core::CodecError> {
    raise_cache_tolerances_within_lane_work_with_workers(ir, ledger, geometry_budget, lane_work, 1)
}

fn raise_cache_tolerances_within_lane_work_with_workers(
    ir: &mut CadIr,
    ledger: &CompletionLedger,
    geometry_budget: &GeometryWorkBudget<'_>,
    lane_work: usize,
    workers: usize,
) -> Result<usize, cadmpeg_core::CodecError> {
    let raised = ledger.raised();
    if raised.is_empty() {
        return Ok(0);
    }
    let mut required = Vec::new();
    let mut unverified = 0_usize;
    {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let owners = ir.geometry.procedural_curve_owners();
        let mut tasks = Vec::new();
        for (position, procedural) in ir.geometry.procedural_curves.iter().enumerate() {
            let Some(effective) = raised.get(&procedural.id) else {
                continue;
            };
            let serialized = procedural
                .cache_fit_tolerance()
                .map_or(0.0, cadmpeg_ir::geometry::legacy_cache::FitTolerance::get);
            if effective.get() <= serialized {
                continue;
            }
            let ProceduralCurveDefinition::Intersection { context, .. } = procedural.definition()
            else {
                continue;
            };
            let Some(owner) = owners.get(procedural.id.as_str()) else {
                continue;
            };
            tasks.push((position, *effective, serialized, context, owner));
        }

        let mut cursor = 0_usize;
        let workers = workers.max(1);
        let batch_cap = workers.max(16);
        if workers > 1 && tasks.len() >= 2 {
            let projections = Projections::current();
            while cursor < tasks.len() && geometry_budget.remaining() >= lane_work {
                let Some(frozen) = geometry_budget.frozen_blend_frame_cache() else {
                    break;
                };
                let end = cursor
                    .checked_add(batch_cap)
                    .map_or(tasks.len(), |end| end.min(tasks.len()));
                let batch = &tasks[cursor..end];
                let mut fork_iter = geometry_budget
                    .ctx
                    .fork_each(workers, batch, |fork, task| {
                        let (_, _, serialized, context, owner) = task;
                        let work = GeometryWorkBudget::forked(fork, lane_work, &frozen);
                        let (reaches, unverified_lane) =
                            Projections::scoped(projections.as_ref(), || {
                                check_cache_raise_lane(&index, owner, context, *serialized, &work)
                            })
                            .ok()?;
                        Some((
                            reaches,
                            unverified_lane,
                            work.consumed(),
                            work.into_blend_frame_fork()?,
                        ))
                    })
                    .into_iter();
                for task in batch {
                    let &(position, effective, serialized, context, owner) = task;
                    let accepted = fork_iter.next().filter(|fork| {
                        let (_, _, work, frames) = &fork.value;
                        !geometry_budget.exhausted()
                            && geometry_budget.remaining() >= lane_work
                            && geometry_budget.remaining() >= *work
                            && geometry_budget.admits_blend_frame_fork(frames)
                            && geometry_budget.ctx.commit_fork(fork)
                    });
                    if let Some(fork) = accepted {
                        let (reaches, unverified_lane, work, frames) = fork.value;
                        let charged = geometry_budget.consume_work(work).is_ok();
                        debug_assert!(charged);
                        geometry_budget.absorb_blend_frame_fork(frames);
                        if !reaches {
                            if unverified_lane {
                                unverified += 1;
                            }
                            required.push((position, effective));
                        }
                    } else {
                        let lane_budget = geometry_budget.charging_slice(lane_work);
                        let (reaches, unverified_lane) = check_cache_raise_lane(
                            &index,
                            owner,
                            context,
                            serialized,
                            &lane_budget,
                        )?;
                        if !reaches {
                            if unverified_lane {
                                unverified += 1;
                            }
                            required.push((position, effective));
                        }
                    }
                }
                cursor = end;
            }
        }
        for task in &tasks[cursor..] {
            let &(position, effective, serialized, context, owner) = task;
            let lane_budget = geometry_budget.charging_slice(lane_work);
            let (reaches, unverified_lane) =
                check_cache_raise_lane(&index, owner, context, serialized, &lane_budget)?;
            if !reaches {
                if unverified_lane {
                    unverified += 1;
                }
                required.push((position, effective));
            }
        }
    }
    for (position, effective) in required {
        if let Some(procedural) = ir.geometry.procedural_curves.get_mut(position) {
            procedural.require_cache_fit_tolerance(effective)?;
        }
    }
    Ok(unverified)
}

fn opposite_chart_transfer_priority<'a>(
    index: &cadmpeg_ir::index::ModelIndex<'a>,
    source_surface: &'a SurfaceId,
    target_surface: &'a SurfaceId,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<u8, cadmpeg_core::decode::ResourceLimit> {
    let Some(surface) = index.surfaces(target_surface.as_str(), cadmpeg_ir::index::StandardIndex)
    else {
        return Ok(3);
    };
    Ok(match surface.geometry.solved() {
        Some(SolvedSurfaceGeometry::Plane(_)) => 0,
        Some(SolvedSurfaceGeometry::Cylinder(_)) => 0,
        Some(SolvedSurfaceGeometry::Cone(_)) => 0,
        Some(SolvedSurfaceGeometry::Sphere(_)) => 0,
        Some(SolvedSurfaceGeometry::Torus(_)) => 0,
        Some(SolvedSurfaceGeometry::Nurbs(_)) => 0,
        Some(SolvedSurfaceGeometry::Transformed(_)) => 1,
        None if blend_boundary_transfer_available(index, source_surface, target_surface)?
            && blend_transfer_contact(index, source_surface, target_surface, ctx)?.is_some() =>
        {
            1
        }
        // A complete blend definition has a bounded spine and boundary
        // parameterization fallback even when its serialized contact chart is
        // absent. Try those targets before generic procedural carriers that
        // can consume a chart-transfer slice without producing a pcurve.
        None if blend_boundary_transfer_available(index, source_surface, target_surface)? => 2,
        None => 3,
        Some(SolvedSurfaceGeometry::Polygonal(_) | SolvedSurfaceGeometry::Unknown { .. }) => 4,
    })
}

fn blend_boundary_transfer_available(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    source_surface: &SurfaceId,
    target_surface: &SurfaceId,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let Some(CircularBlendDefinition { supports, .. }) =
        blend_surface_definition_with_index(index, target_surface)
    else {
        return Ok(false);
    };
    for support in supports {
        if parameterization_equivalent_surfaces_with_index(index, support, source_surface)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn reverse_blend_boundary_transfer_available(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    source_surface: &SurfaceId,
    target_surface: &SurfaceId,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let Some(CircularBlendDefinition {
        supports,
        spine,
        radius,
        ..
    }) = blend_surface_definition_with_index(index, source_surface)
    else {
        return Ok(false);
    };
    for support in supports {
        if parameterization_equivalent_surfaces_with_index(index, support, target_surface)?
            && spine_contact_pcurve_with_index(index, target_surface, spine, radius, 0, ctx)?
                .is_some()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Each attempt reads the grids and blend certificates at the start of its batch.
/// Accept its charges only if the preceding attempts left those reads valid.
fn boundary_attempts<'t, T: Sync, R: Send, S>(
    (tasks, workers): (&'t [T], usize),
    (geometry, transfers): (&GeometryWorkBudget<'_>, &WorkBudget),
    state: &mut S,
    needed: impl Fn(&mut S, &T) -> bool,
    (conflict_surfaces, is_warm): (
        impl Fn(&'t T) -> [Option<&'t SurfaceId>; 2],
        impl Fn(&BlendGrids, &SurfaceId) -> bool,
    ),
    run: impl Fn(
            &T,
            &GeometryWorkBudget<'_>,
            &WorkBudget,
            &mut LaneGrids<'_>,
        ) -> Result<R, cadmpeg_core::CodecError>
        + Sync,
    commit: impl Fn(&mut S, &T, R),
) -> Result<(), cadmpeg_core::CodecError> {
    boundary_attempts_with_speculation(
        (tasks, workers),
        (geometry, transfers),
        state,
        needed,
        ((conflict_surfaces, is_warm), (0, &|_| false)),
        run,
        commit,
    )
}

fn boundary_attempts_with_speculation<'t, T: Sync, R: Send, S>(
    (tasks, workers): (&'t [T], usize),
    (geometry, transfers): (&GeometryWorkBudget<'_>, &WorkBudget),
    state: &mut S,
    needed: impl Fn(&mut S, &T) -> bool,
    ((conflict_surfaces, is_warm), (speculate_shift, defer_speculative)): (
        (
            impl Fn(&'t T) -> [Option<&'t SurfaceId>; 2],
            impl Fn(&BlendGrids, &SurfaceId) -> bool,
        ),
        (usize, &impl Fn(&'t T) -> bool),
    ),
    run: impl Fn(
            &T,
            &GeometryWorkBudget<'_>,
            &WorkBudget,
            &mut LaneGrids<'_>,
        ) -> Result<R, cadmpeg_core::CodecError>
        + Sync,
    commit: impl Fn(&mut S, &T, R),
) -> Result<(), cadmpeg_core::CodecError> {
    let projections = Projections::current();
    attempt_in_order_conflict_aware_with_speculation(
        ((geometry.ctx, workers.max(1)), (2 * workers.max(1)).max(16)),
        tasks,
        &mut BlendGrids::new(),
        || {
            if geometry.exhausted() || transfers.exhausted() {
                return None;
            }
            Some((
                geometry.frozen_blend_frame_cache()?,
                geometry.remaining(),
                transfers.remaining(),
            ))
        },
        (
            (conflict_surfaces, is_warm),
            (speculate_shift, defer_speculative),
        ),
        |ctx, (frozen, available, samples), grids, task| {
            let work = GeometryWorkBudget::forked(ctx, *available, frozen);
            let transfer = WorkBudget::new(*samples);
            let mut local = LaneGrids::new(grids);
            let value = Projections::scoped(projections.as_ref(), || {
                run(task, &work, &transfer, &mut local)
            })
            .ok()?;
            if work.exhausted() || transfer.exhausted() {
                return None;
            }
            Some((
                value,
                work.consumed(),
                transfer.consumed(),
                work.into_blend_frame_fork()?,
                local.into_parts(),
            ))
        },
        |grids, task, fork| {
            if !needed(state, task) {
                return Ok(TakeOutcome::Committed);
            }
            let accepted = fork.filter(|fork| {
                let (_, work, samples, frames, (_, reads)) = &fork.value;
                !geometry.exhausted()
                    && !transfers.exhausted()
                    && geometry.remaining() >= *work
                    && transfers.remaining() >= *samples
                    && geometry.admits_blend_frame_fork(frames)
                    && reads
                        .iter()
                        .all(|(surface, present)| grids.contains_key(surface) == *present)
                    && geometry.ctx.commit_fork(fork)
            });
            match accepted {
                Some(fork) => {
                    let (value, work, samples, frames, (built, _)) = fork.value;
                    let charged =
                        geometry.consume_work(work).is_ok() && transfers.charge_by(samples);
                    debug_assert!(charged);
                    geometry.absorb_blend_frame_fork(frames);
                    grids.extend(built);
                    commit(state, task, value);
                    Ok(TakeOutcome::Committed)
                }
                None => {
                    let mut local = LaneGrids::new(grids);
                    let value = run(task, geometry, transfers, &mut local)?;
                    grids.extend(local.into_parts().0);
                    commit(state, task, value);
                    Ok(TakeOutcome::ReplayedSerial)
                }
            }
        },
    )
}

type FinCheck<'a, T> = (
    T,
    &'a EdgeId,
    &'a SurfaceId,
    &'a cadmpeg_ir::geometry::pcurve::Pcurve,
    Option<[f64; 2]>,
);

/// Check the endpoints in FIN order using at most `workers` threads.
pub(crate) fn check_fin_endpoints_with_workers<T: Sync>(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    tasks: &[FinCheck<'_, T>],
    fin_pcurve_check_budget: &GeometryWorkBudget<'_>,
    workers: usize,
) -> Result<Vec<PcurveEndpointCheck>, cadmpeg_core::CodecError> {
    let mut checks = Vec::new();
    boundary_attempts(
        (tasks, workers),
        (fin_pcurve_check_budget, &WorkBudget::new(0)),
        &mut checks,
        |_, _| true,
        (
            |&(_, _, support, _, _)| [is_blend_surface(index, support).then_some(support), None],
            |_, surface| {
                fin_pcurve_check_budget
                    .blend_frame_cache()
                    .borrow()
                    .has_surface_warm(surface)
            },
        ),
        |&(_, edge, support, carrier, parameter_range), work, _, _| {
            Ok(pcurve_endpoint_check_with_index_and_budget(
                index,
                edge,
                support,
                &carrier.geometry,
                parameter_range,
                carrier
                    .fit_tolerance()
                    .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
                &work.phase(MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK),
            )?)
        },
        |checks, _, check| checks.push(check),
    )?;
    Ok(checks)
}

struct ExactBoundary<'a> {
    id: &'a ProceduralCurveId,
    owner: &'a CurveId,
    supports: [&'a SurfaceId; 2],
    endpoints: [Point3; 2],
    range: [f64; 2],
    tolerance: cadmpeg_ir::scalar::NonNegativeReal,
}

fn exact_boundary_pair<'a>(
    model_index: &cadmpeg_ir::index::ModelIndex<'a>,
    task: &ExactBoundary<'a>,
    geometry_budget: &GeometryWorkBudget<'_>,
    transfer_budget: &WorkBudget,
    blend_parameter_grids: &mut LaneGrids<'_>,
) -> Result<Option<[PcurveGeometry; 2]>, cadmpeg_core::CodecError> {
    let ExactBoundary {
        owner,
        supports,
        endpoints,
        range,
        tolerance: admitted_tolerance,
        ..
    } = *task;
    let tolerance = admitted_tolerance.get();
    let [first_surface, second_surface] = supports;
    let c1 = exact_boundary_pcurve_with_index(
        model_index,
        owner,
        first_surface,
        endpoints,
        range,
        admitted_tolerance,
        geometry_budget,
    )?;
    let c2 = exact_boundary_pcurve_with_index(
        model_index,
        owner,
        second_surface,
        endpoints,
        range,
        admitted_tolerance,
        geometry_budget,
    )?;
    let candidates = [c1, c2];
    let out = match candidates {
        [Some(first), Some(second)] => {
            if coincident_pcurve_pair_with_index(
                model_index,
                [first_surface, second_surface],
                [&first, &second],
                range,
                admitted_tolerance,
                geometry_budget,
            )? {
                Some([first, second])
            } else {
                let r1 = transfer_intersection_pcurve(
                    model_index,
                    &PcurveTransfer {
                        curve: owner,
                        source_surface: first_surface,
                        source_pcurve: &first,
                        target_surface: second_surface,
                        parameter_range: range,
                        tolerance,
                    },
                    transfer_budget,
                    geometry_budget,
                    blend_parameter_grids,
                )?
                .map(|transferred| [first.clone(), transferred]);
                let r2 = transfer_intersection_pcurve(
                    model_index,
                    &PcurveTransfer {
                        curve: owner,
                        source_surface: second_surface,
                        source_pcurve: &second,
                        target_surface: first_surface,
                        parameter_range: range,
                        tolerance,
                    },
                    transfer_budget,
                    geometry_budget,
                    blend_parameter_grids,
                )?
                .map(|transferred| [transferred, second.clone()]);
                match [r1, r2] {
                    [Some(pair), None] | [None, Some(pair)] => Some(pair),
                    _ => None,
                }
            }
        }
        [Some(first), None] => transfer_intersection_pcurve(
            model_index,
            &PcurveTransfer {
                curve: owner,
                source_surface: first_surface,
                source_pcurve: &first,
                target_surface: second_surface,
                parameter_range: range,
                tolerance,
            },
            transfer_budget,
            geometry_budget,
            blend_parameter_grids,
        )?
        .map(|transferred| [first, transferred]),
        [None, Some(second)] => transfer_intersection_pcurve(
            model_index,
            &PcurveTransfer {
                curve: owner,
                source_surface: second_surface,
                source_pcurve: &second,
                target_surface: first_surface,
                parameter_range: range,
                tolerance,
            },
            transfer_budget,
            geometry_budget,
            blend_parameter_grids,
        )?
        .map(|transferred| [transferred, second]),
        [None, None] => None,
    };
    Ok(out)
}

/// Complete exact-boundary intersection pcurves within the transfer and geometry budgets.
///
/// Both boundary pcurves derive from the supports and the edge vertices, so a
/// lane takes the same pcurves whether or not its opposite side is already
/// present; only the missing sides are set. `scope` holds the first procedural
/// curve of the current stream and the sink of the cache fit tolerances the
/// completed lanes require.
pub fn complete_exact_boundary_intersection_pcurves_with_budget(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    scope: (usize, &CompletionLedger),
    transfer_budget: &TransferBudget<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    complete_exact_boundary_intersection_pcurves_with_budget_and_workers(
        ir,
        annotations,
        scope,
        transfer_budget,
        geometry_budget,
        cadmpeg_core::parallelism(),
    )
}

/// Complete exact boundary intersection pcurves using at most `workers` threads.
pub(crate) fn complete_exact_boundary_intersection_pcurves_with_budget_and_workers(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    scope: (usize, &CompletionLedger),
    transfer_budget: &TransferBudget<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
    workers: usize,
) -> Result<(), cadmpeg_core::CodecError> {
    let (procedural_start, raises) = scope;
    let model_index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let vertex_points = vertex_point_positions(ir);
    let edges_by_curve = edge_indices_by_curve(ir);
    let mut procedural_indices = Lookup::<ProceduralCurveId, usize>::default();
    for (index, procedural) in ir.geometry.procedural_curves.iter().enumerate() {
        let procedural_key = procedural.id.clone();

        procedural_indices.entry(procedural_key).or_insert(index);
    }
    let mut tasks = Vec::new();
    let owners = ir.geometry.procedural_curve_owners();
    let mut replacements = Vec::new();
    for procedural in ir.geometry.procedural_curves.iter().skip(procedural_start) {
        let Some(owner) = owners.get(procedural.id.as_str()) else {
            continue;
        };
        let Some(edge_indices) = edges_by_curve.get(owner) else {
            continue;
        };
        let [edge_index] = edge_indices.as_slice() else {
            continue;
        };
        let Some(edge) = ir.geometry.edges.get(*edge_index) else {
            continue;
        };
        let (supports, endpoints, range, admitted_tolerance) = match procedural.definition() {
            ProceduralCurveDefinition::Intersection { context, .. } => {
                if !context.sides().iter().any(|side| side.pcurve.is_none()) {
                    continue;
                }
                let [Some(first_support), Some(second_support)] =
                    [0, 1].map(|side| context.sides()[side].surface.as_ref())
                else {
                    continue;
                };
                let Some([Some(start_point), Some(end_point)]) = edge.ends.as_ref().map(|ends| {
                    [&ends.start, &ends.end].map(|vertex| vertex_points.get(vertex).copied())
                }) else {
                    continue;
                };
                let Some(tolerance) = edge.tolerance.map(|tolerance| {
                    cadmpeg_ir::scalar::NonNegativeReal::from(
                        cadmpeg_ir::scalar::PositiveReal::from_assigned_length(tolerance),
                    )
                }) else {
                    continue;
                };
                let range = edge
                    .param_range()
                    .map(cadmpeg_ir::units::FiniteVector::get)
                    .and_then(ordered_parameter_range)
                    .unwrap_or_else(|| context.parameter_range().endpoints());
                (
                    [first_support, second_support],
                    [start_point, end_point],
                    range,
                    tolerance,
                )
            }
            ProceduralCurveDefinition::TolerantIntersection {
                construction: intersection,
                parameterization: None,
                ..
            } => {
                let supports = intersection.supports();
                let endpoints = intersection.endpoints();
                let tolerance = intersection.tolerance();

                let range = if edge.start() == edge.end()
                    && model_index
                        .curves(owner.as_str(), cadmpeg_ir::index::StandardIndex)
                        .is_some_and(|curve| {
                            matches!(
                                curve.geometry.solved(),
                                Some(
                                    SolvedCurveGeometry::Circle(_)
                                        | SolvedCurveGeometry::Ellipse(_)
                                )
                            )
                        }) {
                    [0.0, std::f64::consts::TAU]
                } else {
                    [0.0, 1.0]
                };
                (
                    supports.each_ref(),
                    (*endpoints).map(cadmpeg_ir::units::FinitePoint3::get),
                    range,
                    tolerance,
                )
            }
            _ => continue,
        };
        tasks.push(ExactBoundary {
            id: &procedural.id,
            owner,
            supports,
            endpoints,
            range,
            tolerance: admitted_tolerance,
        });
    }
    boundary_attempts(
        (&tasks, workers),
        (geometry_budget, transfer_budget),
        &mut replacements,
        |_, _| true,
        (
            |task: &ExactBoundary<'_>| {
                [
                    is_blend_surface(&model_index, task.supports[0]).then_some(task.supports[0]),
                    is_blend_surface(&model_index, task.supports[1]).then_some(task.supports[1]),
                ]
            },
            |grids, surface| {
                grids.contains_key(surface)
                    || geometry_budget
                        .blend_frame_cache()
                        .borrow()
                        .has_surface_warm(surface)
            },
        ),
        |task, work, transfers, grids| {
            exact_boundary_pair(&model_index, task, work, transfers, grids)
        },
        |replacements, task, result| {
            if let Some(pcurves) = result {
                replacements.push((
                    task.id.clone(),
                    pcurves,
                    cadmpeg_ir::geometry::legacy_cache::FitTolerance::from(task.tolerance),
                    curve_is_cache_backed_with_index(&model_index, task.owner),
                    task.owner.clone(),
                    task.range,
                ));
            }
        },
    )?;
    drop(model_index);
    let mut bounded_tolerant_curves = Vec::new();
    for (procedural_id, pcurves, tolerance, cache_backed, curve, range) in replacements {
        let Some(procedural_index) = procedural_indices.get(&procedural_id).copied() else {
            continue;
        };
        let Some(procedural) = ir.geometry.procedural_curves.get_mut(procedural_index) else {
            continue;
        };
        let mut tolerant_range = None;
        let completed = procedural.edit_definition(|definition| match definition {
            ProceduralCurveDefinition::Intersection { context, .. } => {
                let mut completed = false;
                for (side, pcurve) in pcurves.into_iter().enumerate() {
                    if context.sides()[side].pcurve.is_none() {
                        context.set_unmapped_pcurve(side, Some(pcurve));
                        completed = true;
                    }
                }
                completed
            }
            ProceduralCurveDefinition::TolerantIntersection {
                parameterization, ..
            } if parameterization.is_none() => {
                let Ok(completed) = TolerantIntersectionParameterization::try_new(pcurves, range)
                else {
                    return false;
                };
                tolerant_range = Some(completed.parameter_range());
                *parameterization = Some(completed);
                true
            }
            _ => false,
        });
        if !completed {
            continue;
        }
        if cache_backed {
            raises.require(&procedural.id, tolerance);
        }
        if let Some(range) = tolerant_range {
            bounded_tolerant_curves.push((curve, range));
        }
    }
    for (curve, range) in bounded_tolerant_curves {
        let Some(edge_indices) = edges_by_curve.get(&curve) else {
            continue;
        };
        let [edge_index] = edge_indices.as_slice() else {
            continue;
        };
        if let Some(edge) = ir.geometry.edges.get_mut(*edge_index) {
            edge.set_param_range(Some(cadmpeg_ir::topology::ParameterInterval::from(range)));
            annotations
                .derived(&edge.id, "param_range")
                .map_err(cadmpeg_core::CodecError::from)?;
        }
    }
    Ok(())
}

fn curve_is_cache_backed_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    curve: &CurveId,
) -> bool {
    index
        .curves(curve.as_str(), cadmpeg_ir::index::StandardIndex)
        .is_some_and(|carrier| {
            carrier.geometry.solved_cache().is_some()
                || !matches!(&carrier.geometry, CurveGeometry::Procedural { .. })
        })
}

fn affine_pcurve_coordinate(range: [f64; 2], values: [f64; 2]) -> Option<(f64, f64)> {
    let direction = (values[1] - values[0]) / (range[1] - range[0]);
    let origin = values[0] - direction * range[0];
    if direction.is_finite() && origin.is_finite() && (direction != 0.0 || values[0] == values[1]) {
        return Some((origin, direction));
    }
    if values[0] == values[1] {
        return Some((values[0], 0.0));
    }
    let source = cadmpeg_ir::topology::IncreasingParameterInterval::new(range)?;
    let reversed = values[0] > values[1];
    let target = cadmpeg_ir::topology::IncreasingParameterInterval::new([
        values[0].min(values[1]),
        values[0].max(values[1]),
    ])?;
    let (scale, _) = source.affine_coefficients_to(target)?;
    let origin = target
        .map_from(source, cadmpeg_ir::scalar::FiniteReal::ZERO, reversed)
        .ok()?
        .get();
    Some((origin, if reversed { -scale.get() } else { scale.get() }))
}

fn finite_parameter_sample(range: [f64; 2], ordinal: usize, count: usize) -> Option<f64> {
    let ordinal = cadmpeg_core::convert::f64_from_index(ordinal)?;
    let count = cadmpeg_core::convert::f64_from_index(count)?;
    let parameter = range[0] + (range[1] - range[0]) * ordinal / count;
    if parameter.is_finite() {
        Some(parameter)
    } else {
        let fraction = ordinal / count;
        Some(range[0].mul_add(1.0 - fraction, range[1] * fraction))
    }
}

fn exact_boundary_pcurve_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    curve: &CurveId,
    surface: &SurfaceId,
    endpoints: [Point3; 2],
    range: [f64; 2],
    tolerance: cadmpeg_ir::scalar::NonNegativeReal,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<PcurveGeometry>, cadmpeg_core::decode::ResourceLimit> {
    if !range[0].is_finite() || !range[1].is_finite() || range[0] >= range[1] {
        return Ok(None);
    }
    let nonnegative_tolerance = tolerance;
    let tolerance = tolerance.get();
    let Some(carrier) = index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    if let Some(candidate) = exact_analytic_isocurve_pcurve_with_index_and_budget(
        index,
        curve,
        surface,
        range,
        tolerance,
        geometry_budget,
    )? {
        return Ok(Some(candidate));
    }
    let Some(curve_carrier) = index.curves(curve.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    let Some(solved_curve) = curve_carrier.geometry.solved() else {
        return Ok(None);
    };
    let Some(curve_breaks) = exact_boundary_curve_breaks(solved_curve, range) else {
        return Ok(None);
    };
    if matches!(
        carrier.geometry.solved(),
        Some(SolvedSurfaceGeometry::Plane(_))
    ) {
        let [first, second] =
            endpoints.map(|endpoint| analytic_surface_parameters(&carrier.geometry, endpoint));
        let (Some(first), Some(second)) = (first, second) else {
            return Ok(None);
        };
        let [first, second] = [first, second].map(Point2::from);
        for (endpoint, parameter) in endpoints.into_iter().zip([first, second]) {
            if !geometry_budget.charge() {
                return Ok(None);
            }
            let Some(mapped) = decoded_surface_point_inner_with_budget(
                index,
                surface,
                parameter.u,
                parameter.v,
                0,
                geometry_budget,
            )?
            else {
                return Ok(None);
            };
            let error = Point3::distance(mapped, endpoint);
            if !error.is_finite() || error > tolerance {
                return Ok(None);
            }
        }
        let Some((origin_u, direction_u)) = affine_pcurve_coordinate(range, [first.u, second.u])
        else {
            return Ok(None);
        };
        let Some((origin_v, direction_v)) = affine_pcurve_coordinate(range, [first.v, second.v])
        else {
            return Ok(None);
        };
        let direction = Point2::new(direction_u, direction_v);
        if !direction.is_finite() || (direction.u == 0.0 && direction.v == 0.0) {
            return Ok(None);
        }
        let candidate = match cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            Point2::new(origin_u, origin_v),
            direction,
        ) {
            Ok(line) => PcurveGeometry::Line(line),
            Err(_) => {
                let Ok(nurbs) = PcurveNurbs::from_lanes(
                    1,
                    vec![range[0], range[0], range[1], range[1]],
                    vec![first, second],
                    None,
                    false,
                ) else {
                    return Ok(None);
                };
                PcurveGeometry::Nurbs { nurbs }
            }
        };
        return Ok(exact_boundary_pcurve_matches_carrier_with_index(
            index,
            &BoundaryCarrierFit {
                curve,
                surface,
                pcurve: &candidate,
                curve_breaks: &curve_breaks,
                range,
                tolerance,
            },
            geometry_budget,
        )?
        .then_some(candidate));
    }
    if matches!(
        carrier.geometry.solved(),
        Some(
            SolvedSurfaceGeometry::Cylinder(_)
                | SolvedSurfaceGeometry::Cone(_)
                | SolvedSurfaceGeometry::Sphere(_)
                | SolvedSurfaceGeometry::Torus(_)
        )
    ) {
        let [first, second] =
            endpoints.map(|endpoint| analytic_surface_parameters(&carrier.geometry, endpoint));
        let (Some(first), Some(second)) = (first, second) else {
            return Ok(None);
        };
        let [first, second] = [first, second].map(Point2::from);
        let Some((varying_origin, varying_scale)) =
            affine_pcurve_coordinate(range, [first.v, second.v])
        else {
            return Ok(None);
        };
        if !varying_scale.is_finite() || varying_scale == 0.0 {
            return Ok(None);
        }
        let candidate = match cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            Point2::new(first.u, varying_origin),
            Point2::new(0.0, varying_scale),
        ) {
            Ok(line) => PcurveGeometry::Line(line),
            Err(_) => {
                if !(first.u == second.u
                    && matches!(
                        carrier.geometry.solved(),
                        Some(SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_))
                    ))
                {
                    return Ok(None);
                }
                let Ok(nurbs) = PcurveNurbs::from_lanes(
                    1,
                    vec![range[0], range[0], range[1], range[1]],
                    vec![first, second],
                    None,
                    false,
                ) else {
                    return Ok(None);
                };
                PcurveGeometry::Nurbs { nurbs }
            }
        };
        for (endpoint, parameter) in endpoints.into_iter().zip(range) {
            let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
                geometry_budget.ctx,
                &candidate,
                parameter,
            ))?
            else {
                return Ok(None);
            };
            if !geometry_budget.charge() {
                return Ok(None);
            }
            let Some(mapped) = decoded_surface_point_inner_with_budget(
                index,
                surface,
                uv.u,
                uv.v,
                0,
                geometry_budget,
            )?
            else {
                return Ok(None);
            };
            let error = Point3::distance(mapped, endpoint);
            if !error.is_finite() || error > tolerance {
                return Ok(None);
            }
        }
        return Ok(exact_boundary_pcurve_matches_carrier_with_index(
            index,
            &BoundaryCarrierFit {
                curve,
                surface,
                pcurve: &candidate,
                curve_breaks: &curve_breaks,
                range,
                tolerance,
            },
            geometry_budget,
        )?
        .then_some(candidate));
    }
    let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) = carrier.geometry.solved() else {
        return Ok(None);
    };
    let Some(domain) = surface_parameter_domain_with_index(index, surface, geometry_budget.ctx)?
    else {
        return Ok(None);
    };
    let axes = domain;
    let mut has_linear_boundary = false;
    for (axis, boundaries) in axes.iter().enumerate() {
        let fixed_axis = if axis == 0 {
            SurfaceParameterAxis::U
        } else {
            SurfaceParameterAxis::V
        };
        for boundary in boundaries.iter().copied() {
            if piecewise_linear_nurbs_surface_isocurve(
                geometry_budget.ctx,
                nurbs,
                fixed_axis,
                boundary,
            )?
            .is_some()
            {
                has_linear_boundary = true;
                break;
            }
        }
        if has_linear_boundary {
            break;
        }
    }
    if !has_linear_boundary {
        return Ok(None);
    }
    let first_parameters = nurbs_surface_parameter_within_nonnegative_tolerance_with_budget(
        geometry_budget.ctx,
        nurbs,
        endpoints[0],
        None,
        nonnegative_tolerance,
        geometry_budget,
    )?;
    let second_parameters = nurbs_surface_parameter_within_nonnegative_tolerance_with_budget(
        geometry_budget.ctx,
        nurbs,
        endpoints[1],
        None,
        nonnegative_tolerance,
        geometry_budget,
    )?;
    let (Some(first_parameters), Some(second_parameters)) = (first_parameters, second_parameters)
    else {
        return Ok(None);
    };
    let parameters = [first_parameters, second_parameters];
    for index in 0..2 {
        if !geometry_budget.charge() {
            return Ok(None);
        }
        let Some(point) = finite_or_refusal(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                .within_work_slice(geometry_budget, |admission| {
                    cadmpeg_ir::eval::decode::nurbs_surface_point(
                        admission,
                        nurbs,
                        parameters[index].u,
                        parameters[index].v,
                    )
                }),
        )?
        else {
            return Ok(None);
        };
        let error = Point3::distance(point.get(), endpoints[index]);
        if !error.is_finite() || error > tolerance {
            return Ok(None);
        }
    }
    let mut matched = None;
    let mut match_count = 0;
    for (constant_axis, axis_domain) in axes.into_iter().enumerate() {
        for boundary in axis_domain {
            let varying = if constant_axis == 0 {
                [parameters[0].v, parameters[1].v]
            } else {
                [parameters[0].u, parameters[1].u]
            };
            let Some((varying_origin, delta)) = affine_pcurve_coordinate(range, varying) else {
                continue;
            };
            if !delta.is_finite() || delta == 0.0 {
                continue;
            }
            let (origin, direction, controls) = if constant_axis == 0 {
                (
                    Point2::new(boundary, varying_origin),
                    Point2::new(0.0, delta),
                    varying.map(|value| Point2::new(boundary, value)),
                )
            } else {
                (
                    Point2::new(varying_origin, boundary),
                    Point2::new(delta, 0.0),
                    varying.map(|value| Point2::new(value, boundary)),
                )
            };
            let candidate =
                match cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(origin, direction) {
                    Ok(line) => PcurveGeometry::Line(line),
                    Err(_) => {
                        let Ok(nurbs) = PcurveNurbs::from_lanes(
                            1,
                            vec![range[0], range[0], range[1], range[1]],
                            controls.to_vec(),
                            None,
                            false,
                        ) else {
                            continue;
                        };
                        PcurveGeometry::Nurbs { nurbs }
                    }
                };
            if exact_boundary_pcurve_matches_carrier_with_index(
                index,
                &BoundaryCarrierFit {
                    curve,
                    surface,
                    pcurve: &candidate,
                    curve_breaks: &curve_breaks,
                    range,
                    tolerance,
                },
                geometry_budget,
            )? {
                match_count += 1;
                if match_count == 1 {
                    matched = Some(candidate);
                }
            }
        }
    }
    Ok(if match_count == 1 { matched } else { None })
}

struct BoundaryCarrierFit<'inputs> {
    curve: &'inputs CurveId,
    surface: &'inputs SurfaceId,
    pcurve: &'inputs PcurveGeometry,
    curve_breaks: &'inputs [f64],
    range: [f64; 2],
    tolerance: f64,
}

fn exact_boundary_pcurve_matches_carrier_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    boundary_carrier_fit: &BoundaryCarrierFit<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let &BoundaryCarrierFit {
        curve,
        surface,
        pcurve,
        curve_breaks,
        range,
        tolerance,
    } = boundary_carrier_fit;

    let Some(surface_breaks) =
        boundary_curve_affine_breaks_with_index(index, surface, pcurve, range, geometry_budget)?
    else {
        return Ok(false);
    };
    let mut breaks = Vec::new();
    breaks.extend_from_slice(curve_breaks);
    breaks.extend(surface_breaks);
    breaks.sort_by(f64::total_cmp);
    breaks.dedup_by(|first, second| first.to_bits() == second.to_bits());
    for parameter in breaks {
        if !geometry_budget.charge() {
            return Ok(false);
        }
        let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
            geometry_budget.ctx,
            pcurve,
            parameter,
        ))?
        else {
            return Ok(false);
        };
        let Some(expected) = decoded_surface_point_inner_with_budget(
            index,
            surface,
            uv.u,
            uv.v,
            0,
            geometry_budget,
        )?
        else {
            return Ok(false);
        };
        let Some(actual) = finite_or_refusal(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                .within_work_slice(geometry_budget, |admission| {
                    model_curve_point_by_id(admission, index, curve, parameter)
                }),
        )?
        else {
            return Ok(false);
        };
        let error = Point3::distance(expected, actual.get());
        if !error.is_finite() || error > tolerance {
            return Ok(false);
        }
    }
    Ok(true)
}

fn exact_boundary_curve_breaks(
    geometry: &SolvedCurveGeometry,
    range: [f64; 2],
) -> Option<Vec<f64>> {
    let mut breaks = match geometry {
        SolvedCurveGeometry::Line(_) => range.to_vec(),
        SolvedCurveGeometry::Nurbs(nurbs)
            if nurbs.degree() == 1
                && !nurbs.periodic()
                && !nurbs.weights().is_some_and(|weights| {
                    weights
                        .windows(2)
                        .any(|pair| pair[0].get().to_bits() != pair[1].get().to_bits())
                }) =>
        {
            let degree = usize::try_from(nurbs.degree()).ok()?;
            let count = nurbs.pole_rows().count();
            if degree > count {
                return None;
            }
            let knots = nurbs.knots().get(degree..=count)?;
            knots.to_vec()
        }
        _ => return None,
    };
    breaks.retain(|parameter| {
        parameter.is_finite() && *parameter >= range[0] && *parameter <= range[1]
    });
    breaks.extend(range);
    breaks.sort_by(f64::total_cmp);
    breaks.dedup_by(|first, second| first.to_bits() == second.to_bits());
    Some(breaks)
}

fn exact_analytic_isocurve_pcurve_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    curve: &CurveId,
    surface: &SurfaceId,
    range: [f64; 2],
    tolerance: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<PcurveGeometry>, cadmpeg_core::decode::ResourceLimit> {
    (|| -> Option<Result<PcurveGeometry, cadmpeg_core::decode::ResourceLimit>> {
        const SAMPLE_INTERVALS: usize = 8;

        let curve_carrier = (index.curves(curve.as_str(), cadmpeg_ir::index::StandardIndex))?;
        let curve_speed = match curve_carrier.geometry.solved()? {
            SolvedCurveGeometry::Circle(circle_curve) => {
                let radius = circle_curve.radius().get();
                radius.abs()
            }
            SolvedCurveGeometry::Ellipse(ellipse_curve) => {
                let major_radius = ellipse_curve.major_radius().get();
                let minor_radius = ellipse_curve.minor_radius().get();
                major_radius.abs().max(minor_radius.abs())
            }
            _ => return None,
        };
        let surface_carrier = (index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex))?;
        matches!(
            surface_carrier.geometry.solved(),
            Some(
                SolvedSurfaceGeometry::Cylinder(_)
                    | SolvedSurfaceGeometry::Cone(_)
                    | SolvedSurfaceGeometry::Sphere(_)
                    | SolvedSurfaceGeometry::Torus(_)
            )
        )
        .then_some(())?;
        let periods = surface_parameter_periods_with_index(index, surface);
        let mut samples = Vec::new();
        for index in 0..=SAMPLE_INTERVALS {
            let parameter = finite_parameter_sample(range, index, SAMPLE_INTERVALS)?;
            let point = match finite_or_refusal(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                    .within_work_slice(geometry_budget, |admission| {
                        cadmpeg_ir::eval::decode::curve_point(
                            admission,
                            &curve_carrier.geometry,
                            parameter,
                        )
                    }),
            ) {
                Ok(Some(point)) => point,
                Ok(None) => return None,
                Err(limit) => return Some(Err(limit)),
            };
            samples.push(Point2::from(analytic_surface_parameters(
                &surface_carrier.geometry,
                point.get(),
            )?));
        }
        unwrap_periodic_lane(periods, &mut samples);
        let parameter_span = range[1] - range[0];
        let first = *samples.first()?;
        let last = *samples.last()?;
        let mut direction = Point2::new(
            (last.u - first.u) / parameter_span,
            (last.v - first.v) / parameter_span,
        );
        let angular_tolerance = (tolerance / curve_speed.max(tolerance))
            .max(EPS_PCURVES_EXACT_ANALYTIC_ISOCURVE_PCURVE_E10);
        let u_constant = samples
            .iter()
            .all(|uv| (uv.u - first.u).abs() <= angular_tolerance);
        let v_constant = samples
            .iter()
            .all(|uv| (uv.v - first.v).abs() <= angular_tolerance);
        match (u_constant, v_constant) {
            (true, false) => direction.u = 0.0,
            (false, true) => direction.v = 0.0,
            _ => return None,
        }
        let varying_scale = if direction.u == 0.0 {
            &mut direction.v
        } else {
            &mut direction.u
        };
        (((*varying_scale).abs() - 1.0).abs() <= angular_tolerance).then_some(())?;
        *varying_scale = varying_scale.signum();
        let candidate = PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(
                    first.u - direction.u * range[0],
                    first.v - direction.v * range[0],
                ),
                direction,
            )
            .ok()?,
        );
        let parameter = range[0];
        let uv = match finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
            geometry_budget.ctx,
            &candidate,
            parameter,
        )) {
            Ok(Some(uv)) => uv,
            Ok(None) => return None,
            Err(limit) => return Some(Err(limit)),
        };
        if !geometry_budget.charge() {
            return None;
        }
        let surface_jet = match finite_or_refusal(surface_second_partials(
            geometry_budget.ctx,
            &surface_carrier.geometry,
            uv.u,
            uv.v,
        )) {
            Ok(Some(jet)) => jet.into_raw(),
            Ok(None) => return None,
            Err(limit) => return Some(Err(limit)),
        };
        let curve_position = match finite_or_refusal(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                .within_work_slice(geometry_budget, |admission| {
                    cadmpeg_ir::eval::decode::curve_point(
                        admission,
                        &curve_carrier.geometry,
                        parameter,
                    )
                }),
        ) {
            Ok(Some(point)) => point,
            Ok(None) => return None,
            Err(limit) => return Some(Err(limit)),
        };
        let curve_tangent = match finite_or_refusal(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                .within_work_slice(geometry_budget, |admission| {
                    cadmpeg_ir::eval::decode::curve_tangent(
                        admission,
                        &curve_carrier.geometry,
                        parameter,
                    )
                }),
        ) {
            Ok(Some(tangent)) => tangent,
            Ok(None) => return None,
            Err(limit) => return Some(Err(limit)),
        };
        let curve_acceleration = match finite_or_refusal(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                .within_work_slice(geometry_budget, |admission| {
                    cadmpeg_ir::eval::curve_second_derivative(
                        admission,
                        &curve_carrier.geometry,
                        parameter,
                    )
                }),
        ) {
            Ok(Some(acceleration)) => acceleration,
            Ok(None) => return None,
            Err(limit) => return Some(Err(limit)),
        };
        let surface_tangent = Vector3::new(
            direction.u * surface_jet.du.x + direction.v * surface_jet.dv.x,
            direction.u * surface_jet.du.y + direction.v * surface_jet.dv.y,
            direction.u * surface_jet.du.z + direction.v * surface_jet.dv.z,
        );
        let surface_acceleration = Vector3::new(
            direction.u * direction.u * surface_jet.duu.x
                + 2.0 * direction.u * direction.v * surface_jet.duv.x
                + direction.v * direction.v * surface_jet.dvv.x,
            direction.u * direction.u * surface_jet.duu.y
                + 2.0 * direction.u * direction.v * surface_jet.duv.y
                + direction.v * direction.v * surface_jet.dvv.y,
            direction.u * direction.u * surface_jet.duu.z
                + 2.0 * direction.u * direction.v * surface_jet.duv.z
                + direction.v * direction.v * surface_jet.dvv.z,
        );
        let vector_error = |first: Vector3, second: Vector3| {
            ((first.x - second.x).powi(2)
                + (first.y - second.y).powi(2)
                + (first.z - second.z).powi(2))
            .sqrt()
        };
        (Point3::distance(curve_position.get(), surface_jet.point) <= tolerance
            && vector_error(curve_tangent.get(), surface_tangent) <= tolerance
            && vector_error(curve_acceleration.get(), surface_acceleration) <= tolerance)
            .then_some(())?;
        Some(Ok(candidate))
    })()
    .transpose()
}

fn coincident_pcurve_pair_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surfaces: [&SurfaceId; 2],
    pcurves: [&PcurveGeometry; 2],
    range: [f64; 2],
    tolerance: cadmpeg_ir::scalar::NonNegativeReal,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    if !range[0].is_finite() || !range[1].is_finite() || range[0] >= range[1] {
        return Ok(false);
    }
    let tolerance = tolerance.get();
    let separation = |parameter| -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
        if !geometry_budget.charge() {
            return Ok(None);
        }
        let evaluate = |side| -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
            let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
                geometry_budget.ctx,
                pcurves[side],
                parameter,
            ))?
            else {
                return Ok(None);
            };
            decoded_surface_point_inner_with_budget(
                index,
                surfaces[side],
                uv.u,
                uv.v,
                0,
                geometry_budget,
            )
        };
        let (Some(first), Some(second)) = (evaluate(0)?, evaluate(1)?) else {
            return Ok(None);
        };
        let distance = Point3::distance(first, second);
        Ok(distance.is_finite().then_some(distance))
    };
    let affine_breaks = [
        boundary_curve_affine_breaks_with_index(
            index,
            surfaces[0],
            pcurves[0],
            range,
            geometry_budget,
        )?,
        boundary_curve_affine_breaks_with_index(
            index,
            surfaces[1],
            pcurves[1],
            range,
            geometry_budget,
        )?,
    ];
    if let [Some(mut breaks), Some(second)] = affine_breaks {
        breaks.extend(second);
        breaks.sort_by(f64::total_cmp);
        breaks.dedup();
        for parameter in breaks {
            if !separation(parameter)?.is_some_and(|value| value <= tolerance) {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    let first_speed =
        boundary_curve_speed_bound_with_index(index, surfaces[0], pcurves[0], geometry_budget)?;
    let second_speed =
        boundary_curve_speed_bound_with_index(index, surfaces[1], pcurves[1], geometry_budget)?;
    let (Some(first_speed), Some(second_speed)) = (first_speed, second_speed) else {
        return Ok(false);
    };
    let speed_bound = first_speed + second_speed;
    for parameter in range {
        if !separation(parameter)?.is_some_and(|value| value <= tolerance) {
            return Ok(false);
        }
    }
    let mut intervals = Vec::new();
    intervals.push(range);
    while let Some([start, end]) = intervals.pop() {
        if !geometry_budget.charge() {
            return Ok(false);
        }
        let Some(middle) = finite_parameter_sample([start, end], 1, 2) else {
            return Ok(false);
        };
        let Some(middle_separation) = separation(middle)? else {
            return Ok(false);
        };
        if middle_separation > tolerance {
            return Ok(false);
        }
        let span = end - start;
        let half_span = if span.is_finite() {
            span * 0.5
        } else {
            end * 0.5 - start * 0.5
        };
        let maximum_separation = middle_separation + speed_bound * half_span;
        if maximum_separation <= tolerance {
            continue;
        }
        if middle == start || middle == end {
            return Ok(false);
        }
        intervals.push([middle, end]);
        intervals.push([start, middle]);
    }
    Ok(true)
}

fn boundary_curve_affine_breaks_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    pcurve: &PcurveGeometry,
    range: [f64; 2],
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Vec<f64>>, cadmpeg_core::decode::ResourceLimit> {
    (|| -> Option<Result<Vec<f64>, cadmpeg_core::decode::ResourceLimit>> {
        let carrier = (index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex))?;
        if matches!(
            carrier.geometry.solved(),
            Some(SolvedSurfaceGeometry::Plane(_))
        ) {
            return Some(Ok(range.to_vec()));
        }
        if matches!(
            carrier.geometry.solved(),
            Some(SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_))
        ) {
            if let PcurveGeometry::Nurbs { nurbs } = pcurve {
                let points = nurbs.control_points();
                if nurbs.degree() == 1
                    && !nurbs.periodic()
                    && points.len() == 2
                    && !nurbs
                        .weights()
                        .is_some_and(|weights| weights.windows(2).any(|pair| pair[0] != pair[1]))
                    && points[0].u == points[1].u
                    && nurbs.knots().as_slice() == [range[0], range[0], range[1], range[1]]
                {
                    return Some(Ok(range.to_vec()));
                }
            }
        }
        if let (Some(SolvedSurfaceGeometry::Nurbs(surface)), PcurveGeometry::Nurbs { nurbs }) =
            (carrier.geometry.solved(), pcurve)
        {
            let points = nurbs.control_points();
            if nurbs.degree() == 1
                && !nurbs.periodic()
                && points.len() == 2
                && !nurbs
                    .weights()
                    .is_some_and(|weights| weights.windows(2).any(|pair| pair[0] != pair[1]))
                && nurbs.knots().as_slice() == [range[0], range[0], range[1], range[1]]
            {
                let (axis, fixed, varying) = if points[0].u == points[1].u {
                    (
                        SurfaceParameterAxis::U,
                        points[0].u,
                        [points[0].v, points[1].v],
                    )
                } else if points[0].v == points[1].v {
                    (
                        SurfaceParameterAxis::V,
                        points[0].v,
                        [points[0].u, points[1].u],
                    )
                } else {
                    return None;
                };
                let isocurve = match piecewise_linear_nurbs_surface_isocurve(
                    geometry_budget.ctx,
                    surface,
                    axis,
                    fixed,
                ) {
                    Ok(Some(isocurve)) => isocurve,
                    Ok(None) => return None,
                    Err(limit) => return Some(Err(limit)),
                };
                let degree = usize::try_from(isocurve.degree()).ok()?;
                let count = isocurve.pole_rows().count();
                let mut breaks = Vec::new();
                for parameter in isocurve.knots().get(degree..=count)? {
                    let Some(fraction) =
                        cadmpeg_ir::math::parameter_fraction(*parameter, varying[0], varying[1])
                    else {
                        continue;
                    };
                    let Some(mapped) =
                        cadmpeg_ir::math::interpolate(range[0], range[1], fraction.get())
                            .map(cadmpeg_ir::scalar::FiniteReal::get)
                    else {
                        continue;
                    };
                    breaks.push(mapped);
                }
                breaks.extend(range);
                return Some(Ok(breaks));
            }
        }
        let PcurveGeometry::Line(line_pcurve) = pcurve else {
            return None;
        };
        let origin = line_pcurve.origin().as_raw();
        let direction = line_pcurve.direction().as_raw();
        match carrier.geometry.solved() {
            Some(SolvedSurfaceGeometry::Cylinder(_))
                if { direction.u == 0.0 && direction.v != 0.0 } =>
            {
                return Some(Ok(range.to_vec()));
            }
            Some(SolvedSurfaceGeometry::Cone(_))
                if { direction.u == 0.0 && direction.v != 0.0 } =>
            {
                return Some(Ok(range.to_vec()));
            }
            Some(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                let (fixed_axis, fixed_parameter, varying_origin, varying_scale) =
                    if direction.u == 0.0 && direction.v != 0.0 {
                        (SurfaceParameterAxis::U, origin.u, origin.v, direction.v)
                    } else if direction.v == 0.0 && direction.u != 0.0 {
                        (SurfaceParameterAxis::V, origin.v, origin.u, direction.u)
                    } else {
                        return None;
                    };
                let isocurve = match piecewise_linear_nurbs_surface_isocurve(
                    geometry_budget.ctx,
                    nurbs,
                    fixed_axis,
                    fixed_parameter,
                ) {
                    Ok(Some(isocurve)) => isocurve,
                    Ok(None) => return None,
                    Err(limit) => return Some(Err(limit)),
                };
                let degree = usize::try_from(isocurve.degree()).ok()?;
                let count = isocurve.pole_rows().count();
                let mut breaks = isocurve.knots().get(degree..=count)?.to_vec();
                for parameter in &mut breaks {
                    *parameter = (*parameter - varying_origin) / varying_scale;
                }
                breaks.retain(|parameter| {
                    parameter.is_finite() && *parameter >= range[0] && *parameter <= range[1]
                });
                breaks.extend(range);
                Some(breaks)
            }
            _ => None,
        }
        .map(Ok)
    })()
    .transpose()
}

fn piecewise_linear_nurbs_surface_isocurve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    surface: &NurbsSurface,
    fixed_axis: SurfaceParameterAxis,
    fixed_parameter: f64,
) -> Result<Option<NurbsCurve>, cadmpeg_core::decode::ResourceLimit> {
    let Some(isocurve) = nurbs_surface_isocurve(ctx, surface, fixed_axis, fixed_parameter)? else {
        return Ok(None);
    };
    if isocurve.degree() != 1 {
        return Ok(None);
    }
    let poles = isocurve.pole_rows();
    for index in 1..poles.count() {
        if poles.weight_at(index - 1).map(f64::to_bits) != poles.weight_at(index).map(f64::to_bits)
        {
            return Ok(None);
        }
    }
    Ok(Some(isocurve))
}

fn boundary_curve_speed_bound_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    pcurve: &PcurveGeometry,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
    let Some(carrier) = index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    let PcurveGeometry::Line(line_pcurve) = pcurve else {
        return Ok(None);
    };
    let origin = line_pcurve.origin().as_raw();
    let direction = line_pcurve.direction().as_raw();
    let affine_speed = || -> Result<Option<f64>, cadmpeg_core::decode::ResourceLimit> {
        let Some(first) = decoded_surface_point_inner_with_budget(
            index,
            surface,
            origin.u,
            origin.v,
            0,
            geometry_budget,
        )?
        else {
            return Ok(None);
        };
        let Some(second) = decoded_surface_point_inner_with_budget(
            index,
            surface,
            origin.u + direction.u,
            origin.v + direction.v,
            0,
            geometry_budget,
        )?
        else {
            return Ok(None);
        };
        let speed = Point3::distance(first, second);
        Ok(speed.is_finite().then_some(speed))
    };
    match carrier.geometry.solved() {
        Some(SolvedSurfaceGeometry::Plane(_)) => affine_speed(),
        Some(SolvedSurfaceGeometry::Cylinder(_))
            if { direction.u == 0.0 && direction.v != 0.0 } =>
        {
            affine_speed()
        }
        Some(SolvedSurfaceGeometry::Cone(_)) if { direction.u == 0.0 && direction.v != 0.0 } => {
            affine_speed()
        }
        Some(SolvedSurfaceGeometry::Cylinder(cylinder_surface))
            if { direction.v == 0.0 && direction.u != 0.0 } =>
        {
            let radius = cylinder_surface.radius().get();
            let speed = radius.abs() * direction.u.abs();
            Ok(speed.is_finite().then_some(speed))
        }
        Some(SolvedSurfaceGeometry::Cone(cone_surface))
            if { direction.v == 0.0 && direction.u != 0.0 } =>
        {
            let radius = cone_surface.radius().get();
            let ratio = cone_surface.ratio().get();
            let half_angle = cone_surface.half_angle().get();
            let local_radius = radius + origin.v * half_angle.tan();
            let speed = local_radius.abs() * ratio.abs().max(1.0) * direction.u.abs();
            Ok(speed.is_finite().then_some(speed))
        }
        Some(SolvedSurfaceGeometry::Sphere(sphere_surface))
            if { direction.v == 0.0 && direction.u != 0.0 } =>
        {
            let radius = sphere_surface.radius().get();
            let speed = radius.abs() * origin.v.cos().abs() * direction.u.abs();
            Ok(speed.is_finite().then_some(speed))
        }
        Some(SolvedSurfaceGeometry::Sphere(sphere_surface))
            if { direction.u == 0.0 && direction.v != 0.0 } =>
        {
            let radius = sphere_surface.radius().get();
            let speed = radius.abs() * direction.v.abs();
            Ok(speed.is_finite().then_some(speed))
        }
        Some(SolvedSurfaceGeometry::Torus(torus_surface))
            if { direction.v == 0.0 && direction.u != 0.0 } =>
        {
            let major_radius = torus_surface.major_radius().get();
            let minor_radius = torus_surface.minor_radius().get();
            let ring_radius = major_radius + minor_radius * origin.v.cos();
            let speed = ring_radius.abs() * direction.u.abs();
            Ok(speed.is_finite().then_some(speed))
        }
        Some(SolvedSurfaceGeometry::Torus(torus_surface))
            if { direction.u == 0.0 && direction.v != 0.0 } =>
        {
            let minor_radius = torus_surface.minor_radius().get();
            let speed = minor_radius.abs() * direction.v.abs();
            Ok(speed.is_finite().then_some(speed))
        }
        Some(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
            let (fixed_axis, fixed_parameter, varying_scale) =
                if direction.u == 0.0 && direction.v != 0.0 {
                    (SurfaceParameterAxis::U, origin.u, direction.v)
                } else if direction.v == 0.0 && direction.u != 0.0 {
                    (SurfaceParameterAxis::V, origin.v, direction.u)
                } else {
                    return Ok(None);
                };
            let Some(isocurve) =
                nurbs_surface_isocurve(geometry_budget.ctx, nurbs, fixed_axis, fixed_parameter)?
            else {
                return Ok(None);
            };
            let Some(bound) = nurbs_curve_speed_bound(&isocurve) else {
                return Ok(None);
            };
            let bound = bound.get() * varying_scale.abs();
            Ok(bound.is_finite().then_some(bound))
        }
        _ => Ok(None),
    }
}

/// Minimum transfer samples admitted while completing one model's opposite
/// charts.
const MIN_COMPLETION_TRANSFER_SAMPLES: usize = 1_024;

/// Transfer samples reserved for each admitted chart candidate before the
/// model-wide ceiling applies.
const COMPLETION_TRANSFER_SAMPLES_PER_CHART: usize = 8;

/// Hard transfer-sample ceiling for one model's opposite-chart completion.
///
/// The candidate-scaled slice prevents a large valid model from starving
/// later charts behind an arbitrary fixed prefix. The ceiling still bounds
/// models whose charts or adaptive subdivisions are pathological.
// resource-cap: MAX_COMPLETION_TRANSFER_SAMPLES = 4
pub const MAX_COMPLETION_TRANSFER_SAMPLES: usize = 65_536;

/// Return the chart-scaled opposite-chart transfer budget limit.
pub(crate) fn completion_transfer_budget_limit(chart_count: usize) -> usize {
    chart_count
        .checked_mul(COMPLETION_TRANSFER_SAMPLES_PER_CHART)
        .map_or(MAX_COMPLETION_TRANSFER_SAMPLES, |samples| {
            samples.clamp(
                MIN_COMPLETION_TRANSFER_SAMPLES,
                MAX_COMPLETION_TRANSFER_SAMPLES,
            )
        })
}

/// Total inverse-surface samples admitted while completing exact-boundary
/// pcurves in one model.
///
/// A partial pcurve would not satisfy the fit contract. This model-wide ceiling
/// keeps unusually curved boundaries from consuming an unbounded amount of
/// work while preserving the adaptive budget needed by valid carriers.
// resource-cap: MAX_EXACT_BOUNDARY_TRANSFER_SAMPLES = 4
pub const MAX_EXACT_BOUNDARY_TRANSFER_SAMPLES: usize = 131_072;

#[derive(Clone, Copy)]
struct BlendTransferContact<'a> {
    blend: &'a SurfaceId,
    support: &'a SurfaceId,
    support_geometry: &'a SurfaceGeometry,
    pcurve: &'a PcurveGeometry,
    support_ordinal: usize,
}

fn blend_transfer_contact<'a>(
    index: &cadmpeg_ir::index::ModelIndex<'a>,
    support: &'a SurfaceId,
    blend: &'a SurfaceId,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<Option<BlendTransferContact<'a>>, cadmpeg_core::decode::ResourceLimit> {
    let Some(CircularBlendDefinition {
        supports,
        spine,
        radius,
        ..
    }) = blend_surface_definition_with_index(index, blend)
    else {
        return Ok(None);
    };
    let mut matched = None;
    for (ordinal, candidate) in supports.into_iter().enumerate() {
        if parameterization_equivalent_surfaces_with_index(index, candidate, support)?
            && matched.replace(ordinal).is_some()
        {
            return Ok(None);
        }
    }
    let Some(support_ordinal) = matched else {
        return Ok(None);
    };
    let Some(carrier) = index.surfaces(support.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    let Some(pcurve) = spine_contact_pcurve_with_index(index, support, spine, radius, 0, ctx)?
    else {
        return Ok(None);
    };
    Ok(Some(BlendTransferContact {
        blend,
        support,
        support_geometry: &carrier.geometry,
        pcurve,
        support_ordinal,
    }))
}

/// One model-wide work budget for opposite-chart pcurve transfer.
pub(crate) type TransferBudget<'a> = WorkBudget;

#[cfg(any(test, feature = "test-support"))]
fn new_transfer_budget() -> TransferBudget<'static> {
    WorkBudget::new(MAX_COMPLETION_TRANSFER_SAMPLES)
}

/// Return whether the transfer budget has stopped.
pub(crate) fn transfer_budget_exhausted(budget: &TransferBudget<'_>) -> bool {
    budget.exhausted() || budget.remaining() == 0
}

/// Certified geometry work of one opposite-chart transfer candidate. A failed
/// candidate cannot consume the model slice and starve later candidates, and
/// unused work remains with the parent budget.
// resource-cap: MAX_TRANSFER_LANE_GEOMETRY_WORK = 4
pub(crate) const MAX_TRANSFER_LANE_GEOMETRY_WORK: usize = 262_144;

struct PcurveTransfer<'inputs, 'a> {
    curve: &'inputs CurveId,
    source_surface: &'a SurfaceId,
    source_pcurve: &'inputs PcurveGeometry,
    target_surface: &'a SurfaceId,
    parameter_range: [f64; 2],
    tolerance: f64,
}

fn transfer_intersection_pcurve<'a>(
    index: &cadmpeg_ir::index::ModelIndex<'a>,
    pcurve_transfer: &PcurveTransfer<'_, 'a>,
    budget: &TransferBudget<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
    blend_parameter_grids: &mut LaneGrids<'_>,
) -> Result<Option<PcurveGeometry>, cadmpeg_core::CodecError> {
    let &PcurveTransfer {
        source_surface,
        target_surface,
        ..
    } = pcurve_transfer;

    let blend_contact =
        blend_transfer_contact(index, source_surface, target_surface, geometry_budget.ctx)?;
    transfer_intersection_pcurve_with_contact_and_budget(
        index,
        pcurve_transfer,
        blend_contact,
        budget,
        geometry_budget,
        blend_parameter_grids,
    )
}

fn transfer_intersection_pcurve_with_contact_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    pcurve_transfer: &PcurveTransfer<'_, '_>,
    blend_contact: Option<BlendTransferContact<'_>>,
    budget: &TransferBudget<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
    blend_parameter_grids: &mut LaneGrids<'_>,
) -> Result<Option<PcurveGeometry>, cadmpeg_core::CodecError> {
    let &PcurveTransfer {
        source_surface,
        target_surface,
        ..
    } = pcurve_transfer;

    let source_geometry = index
        .surfaces(source_surface.as_str(), cadmpeg_ir::index::StandardIndex)
        .and_then(|surface| surface.geometry.solved());
    let target_geometry = index
        .surfaces(target_surface.as_str(), cadmpeg_ir::index::StandardIndex)
        .and_then(|surface| surface.geometry.solved());
    transfer_intersection_pcurve_with_budget(
        index,
        pcurve_transfer,
        &TransferCarriers {
            source_geometry,
            target_geometry,
            blend_contact,
        },
        budget,
        geometry_budget,
        blend_parameter_grids,
    )
}

struct TransferCarriers<'inputs> {
    source_geometry: Option<&'inputs SolvedSurfaceGeometry>,
    target_geometry: Option<&'inputs SolvedSurfaceGeometry>,
    blend_contact: Option<BlendTransferContact<'inputs>>,
}

fn transfer_intersection_pcurve_with_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    pcurve_transfer: &PcurveTransfer<'_, '_>,
    transfer_carriers: &TransferCarriers<'_>,
    budget: &TransferBudget<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
    blend_parameter_grids: &mut LaneGrids<'_>,
) -> Result<Option<PcurveGeometry>, cadmpeg_core::CodecError> {
    const GENERAL_CONTINUATION_STEPS: usize = 16;
    // A complete blend boundary is one continuous image even when its
    // serialized contact chart is absent. Its endpoints and one midpoint
    // seed the same adaptive segment certifier used below; any non-linear
    // portion must still pass the midpoint and quarter-point fit checks
    // before it can be emitted.
    const BLEND_BOUNDARY_CONTINUATION_STEPS: usize = 1;
    let &TransferCarriers {
        source_geometry,
        target_geometry,
        blend_contact,
    } = transfer_carriers;

    let &PcurveTransfer {
        curve,
        source_surface,
        source_pcurve,
        target_surface,
        parameter_range,
        tolerance,
    } = pcurve_transfer;

    let blend_boundary_transfer =
        blend_boundary_transfer_available(index, source_surface, target_surface)?
            || reverse_blend_boundary_transfer_available(
                index,
                source_surface,
                target_surface,
                geometry_budget.ctx,
            )?;
    let continuation_steps = if blend_boundary_transfer {
        BLEND_BOUNDARY_CONTINUATION_STEPS
    } else {
        GENERAL_CONTINUATION_STEPS
    };
    let mut contact_seeds = BlendContactSeedCache::default();

    if !(parameter_range[0].is_finite()
        && parameter_range[1].is_finite()
        && parameter_range[0] < parameter_range[1]
        && tolerance.is_finite()
        && tolerance >= 0.0)
    {
        return Ok(None);
    }
    let Some(first) = transferred_pcurve_sample_with_budget(
        index,
        &TransferredPcurveFit {
            curve,
            source_surface,
            source_pcurve,
            target_surface,
            source_geometry,
            target_geometry,
            tolerance,
            blend_contact,
        },
        &PcurveSampleSeed {
            parameter: parameter_range[0],
            seed: None,
        },
        budget,
        geometry_budget,
        &mut contact_seeds,
        blend_parameter_grids,
    )?
    else {
        return Ok(None);
    };
    let mut coarse = Vec::new();
    coarse.push(first);
    for sample_index in 1..=continuation_steps {
        let Some(parameter) =
            finite_parameter_sample(parameter_range, sample_index, continuation_steps)
        else {
            return Ok(None);
        };
        let Some(sample) = transferred_pcurve_sample_with_budget(
            index,
            &TransferredPcurveFit {
                curve,
                source_surface,
                source_pcurve,
                target_surface,
                source_geometry,
                target_geometry,
                tolerance,
                blend_contact,
            },
            &PcurveSampleSeed {
                parameter,
                seed: coarse.last().map(|sample| sample.1),
            },
            budget,
            geometry_budget,
            &mut contact_seeds,
            blend_parameter_grids,
        )?
        else {
            return Ok(None);
        };
        coarse.push(sample);
    }
    let mut samples = vec![first];
    for pair in coarse.windows(2) {
        let Some(()) = append_transferred_pcurve_segment_with_budget(
            index,
            &TransferredPcurveFit {
                curve,
                source_surface,
                source_pcurve,
                target_surface,
                source_geometry,
                target_geometry,
                tolerance,
                blend_contact,
            },
            &TransferSegment {
                first: pair[0],
                last: pair[1],
                depth: 0,
            },
            TransferOutput {
                samples: &mut samples,
                contact_seeds: &mut contact_seeds,
                blend_parameter_grids,
            },
            budget,
            geometry_budget,
        )?
        else {
            return Ok(None);
        };
    }
    let mut sample_parameters = Vec::new();
    let mut control_points = Vec::new();
    for sample in &samples {
        sample_parameters.push(sample.0);
        control_points.push(sample.1);
    }
    let nurbs = PcurveNurbs::from_lanes(
        1,
        linear_knots(&sample_parameters),
        control_points,
        None,
        false,
    )?;
    Ok(Some(PcurveGeometry::Nurbs { nurbs }))
}

type TransferredPcurveSample = (f64, Point2, Point3);

fn decoded_solved_surface_point_with_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    geometry: &SolvedSurfaceGeometry,
    u: f64,
    v: f64,
    depth: usize,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    if depth >= 32 {
        return Ok(None);
    }
    let evaluated =
        match cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
            .within_work_slice(geometry_budget, |admission| {
                cadmpeg_ir::eval::decode::surface_point_solved(admission, geometry, u, v)
            }) {
            Err(EvaluationFailure::NoValue) => {
                cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                    .within_work_slice(geometry_budget, |admission| {
                        model_surface_point_by_id(admission, index, surface, u, v)
                    })
            }
            direct => direct,
        };
    match evaluated {
        Ok(point) => Ok(Some(point.get())),
        Err(EvaluationFailure::NonFinite(point)) => Ok(Some(point)),
        Err(EvaluationFailure::WorkExhausted) => Ok(None),
        Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit),
        Err(EvaluationFailure::NoValue) => blend_surface_point_inner_with_index_and_budget(
            index,
            surface,
            u,
            v,
            depth + 1,
            geometry_budget,
        ),
    }
}

struct TransferredPcurveFit<'inputs, 'a> {
    curve: &'inputs CurveId,
    source_surface: &'inputs SurfaceId,
    source_pcurve: &'inputs PcurveGeometry,
    target_surface: &'a SurfaceId,
    source_geometry: Option<&'inputs SolvedSurfaceGeometry>,
    target_geometry: Option<&'inputs SolvedSurfaceGeometry>,
    tolerance: f64,
    blend_contact: Option<BlendTransferContact<'inputs>>,
}

struct PcurveSampleSeed {
    parameter: f64,
    seed: Option<Point2>,
}

fn transferred_pcurve_sample_with_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    transferred_pcurve_fit: &TransferredPcurveFit<'_, '_>,
    pcurve_sample_seed: &PcurveSampleSeed,
    budget: &TransferBudget<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
    contact_seeds: &mut BlendContactSeedCache,
    blend_parameter_grids: &mut LaneGrids<'_>,
) -> Result<Option<TransferredPcurveSample>, cadmpeg_core::CodecError> {
    let &PcurveSampleSeed { parameter, seed } = pcurve_sample_seed;

    let &TransferredPcurveFit {
        curve,
        source_surface,
        source_pcurve,
        target_surface,
        source_geometry,
        target_geometry,
        tolerance,
        blend_contact,
    } = transferred_pcurve_fit;

    if !budget.charge() {
        return Ok(None);
    }
    let Some(source_uv) = finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
        geometry_budget.ctx,
        source_pcurve,
        parameter,
    ))?
    else {
        return Ok(None);
    };
    let mut point = if let Some(geometry) = source_geometry {
        decoded_solved_surface_point_with_budget(
            index,
            source_surface,
            geometry,
            source_uv.u,
            source_uv.v,
            0,
            geometry_budget,
        )?
    } else {
        None
    };
    if point.is_none() {
        point = decoded_surface_point_inner_with_budget(
            index,
            source_surface,
            source_uv.u,
            source_uv.v,
            0,
            geometry_budget,
        )?;
    }
    if point.is_none() {
        point = finite_or_refusal(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
                .within_work_slice(geometry_budget, |admission| {
                    model_curve_point_by_id(admission, index, curve, parameter)
                }),
        )?
        .map(cadmpeg_ir::units::FinitePoint3::get);
    }
    let Some(point) = point else {
        return Ok(None);
    };
    let target = BoundaryInverseTarget {
        point,
        seed,
        tolerance,
    };
    // Try the reverse source-pcurve route before the contact route while
    // preserving identical certification precedence.
    let reverse_contact_target_uv = blend_support_parameter_from_source_pcurve(
        index,
        &super::blend::SourcePcurveSample {
            blend: source_surface,
            support: target_surface,
            source_pcurve,
            curve_parameter: parameter,
        },
        target,
        contact_seeds,
        geometry_budget,
    )?;
    let (target_uv, target_certified) = if reverse_contact_target_uv.is_some() {
        (reverse_contact_target_uv, true)
    } else if let Some(contact_target_uv) = if let Some(contact) = blend_contact {
        blend_boundary_parameter_from_contact_pcurve(
            index,
            &super::blend::ContactCurveSample {
                support: contact.support,
                support_geometry: contact.support_geometry,
                contact_pcurve: contact.pcurve,
                blend: contact.blend,
                support_ordinal: contact.support_ordinal,
                support_pcurve: source_pcurve,
                curve_parameter: parameter,
            },
            target,
            geometry_budget,
        )?
    } else {
        None
    } {
        (Some(contact_target_uv), true)
    } else if let Some(target_uv) = blend_boundary_parameter_from_support_pcurve_with_budget(
        index,
        target_surface,
        source_surface,
        source_pcurve,
        parameter,
        target,
        geometry_budget,
    )? {
        (Some(target_uv), true)
    } else if let Some(target_uv) =
        blend_boundary_parameter_from_support_spine_with_index_and_budget(
            index,
            target_surface,
            source_surface,
            point,
            seed,
            tolerance,
            geometry_budget,
        )?
    {
        (Some(target_uv), true)
    } else {
        (
            surface_parameters_for_fit_with_index_and_budget_and_grid_cache(
                index,
                target_surface,
                point,
                seed,
                tolerance,
                geometry_budget,
                blend_parameter_grids,
            )?,
            false,
        )
    };
    let Some(target_uv) = target_uv else {
        return Ok(None);
    };
    let accepted = if target_certified {
        true
    } else {
        let mut candidate = if let Some(geometry) = target_geometry {
            decoded_solved_surface_point_with_budget(
                index,
                target_surface,
                geometry,
                target_uv.u,
                target_uv.v,
                0,
                geometry_budget,
            )?
        } else {
            None
        };
        if candidate.is_none() {
            candidate = decoded_surface_point_inner_with_budget(
                index,
                target_surface,
                target_uv.u,
                target_uv.v,
                0,
                geometry_budget,
            )?;
        }
        candidate.is_some_and(|candidate| Point3::distance(candidate, point) <= tolerance)
            || blend_boundary_spine_geometry_matches_with_index_and_budget(
                index,
                target_surface,
                target_uv,
                point,
                tolerance,
                geometry_budget,
            )?
    };
    Ok(accepted.then_some((parameter, target_uv, point)))
}

fn blend_transfer_point_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    contact: BlendTransferContact<'_>,
    parameter: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point3>, cadmpeg_core::decode::ResourceLimit> {
    let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
        geometry_budget.ctx,
        contact.pcurve,
        parameter,
    ))?
    else {
        return Ok(None);
    };
    decoded_surface_point_with_geometry_and_budget(
        index,
        contact.support,
        contact.support_geometry,
        uv.u,
        uv.v,
        0,
        geometry_budget,
    )
}

/// Session-backed test entry point for blend-boundary spine inversion.
#[cfg(test)]
pub(crate) fn blend_boundary_parameter_from_support_spine(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    blend: &SurfaceId,
    support: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
    tolerance: f64,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    blend_boundary_parameter_from_support_spine_with_index(
        ctx, &index, blend, support, point, seed, tolerance,
    )
}

#[cfg(test)]
fn blend_boundary_parameter_from_support_spine_with_index(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    blend: &SurfaceId,
    support: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
    tolerance: f64,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    blend_boundary_parameter_from_support_spine_with_index_and_budget(
        index,
        blend,
        support,
        point,
        seed,
        tolerance,
        &geometry_budget,
    )
}

pub(super) fn blend_boundary_parameter_from_support_spine_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    blend: &SurfaceId,
    support: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
    tolerance: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let Some(SupportSpineBoundary {
        parameters,
        contact_pcurve_available,
    }) = support_spine_boundary_with_index_and_budget(
        index,
        blend,
        support,
        point,
        seed,
        geometry_budget,
    )?
    else {
        return Ok(None);
    };
    // The boundary invariants certify a support without a contact pcurve
    // before the nested blend frame evaluates, which may recurse through
    // several NURBS supports. A contact pcurve places the boundary point, so
    // the evaluated point certifies a support with a contact pcurve.
    if !contact_pcurve_available
        && blend_boundary_spine_geometry_matches_with_index_and_budget(
            index,
            blend,
            parameters,
            point,
            tolerance,
            geometry_budget,
        )?
    {
        return Ok(Some(parameters));
    }
    blend_surface_point_inner_with_index_and_budget(
        index,
        blend,
        parameters.u,
        parameters.v,
        0,
        geometry_budget,
    )
    .map(|candidate| {
        (candidate.is_some_and(|candidate| Point3::distance(candidate, point) <= tolerance))
            .then_some(parameters)
    })
}

/// Session-backed test entry point for the section-circle boundary reading.
#[cfg(test)]
pub(crate) fn blend_boundary_parameter_on_section_circle(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    blend: &SurfaceId,
    support: &SurfaceId,
    point: Point3,
    tolerance: f64,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    blend_boundary_parameter_on_section_circle_with_index_and_budget(
        &index,
        blend,
        support,
        point,
        None,
        tolerance,
        &geometry_budget,
    )
}

/// The section boundary of `support` at the blend-spine parameter nearest
/// `point`, when `point` lies on the section circle of that parameter: at the
/// blend radius from the spine point and normal to the spine tangent within
/// `tolerance`. The contact on `support` does not take part.
pub(super) fn blend_boundary_parameter_on_section_circle_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    blend: &SurfaceId,
    support: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
    tolerance: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let Some(SupportSpineBoundary { parameters, .. }) =
        support_spine_boundary_with_index_and_budget(
            index,
            blend,
            support,
            point,
            seed,
            geometry_budget,
        )?
    else {
        return Ok(None);
    };
    Ok(blend_boundary_spine_geometry_matches_with_index_and_budget(
        index,
        blend,
        parameters,
        point,
        tolerance,
        geometry_budget,
    )?
    .then_some(parameters))
}

/// The blend parameters of the section boundary on one support at the
/// spine parameter nearest a point.
struct SupportSpineBoundary {
    parameters: Point2,
    /// The support has a spine contact pcurve.
    contact_pcurve_available: bool,
}

fn support_spine_boundary_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    blend: &SurfaceId,
    support: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<SupportSpineBoundary>, cadmpeg_core::decode::ResourceLimit> {
    let Some(CircularBlendDefinition {
        supports,
        spine,
        radius,
        ..
    }) = blend_surface_definition_with_index(index, blend)
    else {
        return Ok(None);
    };
    let mut matched = None;
    for (ordinal, candidate) in supports.iter().enumerate() {
        if parameterization_equivalent_surfaces_with_index(index, candidate, support)?
            && matched.replace(ordinal).is_some()
        {
            return Ok(None);
        }
    }
    let Some(support_ordinal) = matched else {
        return Ok(None);
    };
    let contact_pcurve_available = spine_contact_pcurve_with_index(
        index,
        supports[support_ordinal],
        spine,
        radius,
        0,
        geometry_budget.ctx,
    )?
    .is_some();
    let Some(parameter) = closest_spine_parameter_with_index_and_budget(
        index,
        spine,
        point,
        seed.map(|seed| seed.u),
        geometry_budget,
    ) else {
        return Ok(None);
    };
    let boundary = blend_support_section_boundary_with_index_and_budget(
        index,
        blend,
        support_ordinal,
        parameter,
        geometry_budget,
    )?;
    Ok(Some(SupportSpineBoundary {
        parameters: Point2::new(parameter, boundary),
        contact_pcurve_available,
    }))
}

fn blend_boundary_spine_geometry_matches_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    blend: &SurfaceId,
    parameters: Point2,
    point: Point3,
    tolerance: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    if parameters.v.to_bits() != 0.0f64.to_bits() && parameters.v.to_bits() != 1.0f64.to_bits() {
        return Ok(false);
    }
    let Some(CircularBlendDefinition { spine, radius, .. }) =
        blend_surface_definition_with_index(index, blend)
    else {
        return Ok(false);
    };
    let Some(center) = finite_or_refusal(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
            .within_work_slice(geometry_budget, |admission| {
                model_curve_point_by_id(admission, index, spine, parameters.u)
            }),
    )?
    else {
        return Ok(false);
    };
    let Some(radial) = FiniteVector3::new(Vector3::new(
        point.x - center.x,
        point.y - center.y,
        point.z - center.z,
    )) else {
        return Ok(false);
    };
    let distance = radial.norm();
    if !distance.is_finite() || (distance - radius).abs() > tolerance {
        return Ok(false);
    }
    let Some(radial) = radial.unit_nonzero() else {
        return Ok(false);
    };
    let Some(curve) = index.curves(spine.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(false);
    };
    let Some(tangent) = finite_or_refusal(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(geometry_budget.ctx)
            .within_work_slice(geometry_budget, |admission| {
                cadmpeg_ir::eval::decode::curve_tangent(admission, &curve.geometry, parameters.u)
            }),
    )?
    .and_then(FiniteVector3::unit_nonzero) else {
        return Ok(false);
    };
    let angular_tolerance =
        (tolerance / radius).max(EPS_PCURVES_BLEND_BOUNDARY_SPINE_GEOMETRY_MATCHES_E8);
    Ok(radial.dot(tangent).abs() <= angular_tolerance)
}

struct TransferSegment {
    first: TransferredPcurveSample,
    last: TransferredPcurveSample,
    depth: usize,
}

struct TransferOutput<'inputs, 'a> {
    samples: &'inputs mut Vec<TransferredPcurveSample>,
    contact_seeds: &'inputs mut BlendContactSeedCache,
    blend_parameter_grids: &'inputs mut LaneGrids<'a>,
}

fn append_transferred_pcurve_segment_with_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    transferred_pcurve_fit: &TransferredPcurveFit<'_, '_>,
    transfer_segment: &TransferSegment,
    transfer_output: TransferOutput<'_, '_>,
    budget: &TransferBudget<'_>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<()>, cadmpeg_core::CodecError> {
    let TransferOutput {
        samples,
        contact_seeds,
        blend_parameter_grids,
    } = transfer_output;

    let &TransferSegment { first, last, depth } = transfer_segment;

    let &TransferredPcurveFit {
        curve,
        source_surface,
        source_pcurve,
        target_surface,
        source_geometry,
        target_geometry,
        tolerance,
        blend_contact,
    } = transferred_pcurve_fit;

    let midpoint_parameter = f64::midpoint(first.0, last.0);
    let midpoint_seed = Point2::new(
        f64::midpoint(first.1.u, last.1.u),
        f64::midpoint(first.1.v, last.1.v),
    );
    let Some(midpoint) = transferred_pcurve_sample_with_budget(
        index,
        transferred_pcurve_fit,
        &PcurveSampleSeed {
            parameter: midpoint_parameter,
            seed: Some(midpoint_seed),
        },
        budget,
        geometry_budget,
        contact_seeds,
        blend_parameter_grids,
    )?
    else {
        return Ok(None);
    };
    let fits = (|| -> Result<bool, cadmpeg_core::CodecError> {
        for fraction in [0.25, 0.5, 0.75] {
            let parameter = first.0 + fraction * (last.0 - first.0);
            let uv = Point2::new(
                first.1.u + fraction * (last.1.u - first.1.u),
                first.1.v + fraction * (last.1.v - first.1.v),
            );
            let source_point = if fraction == 0.5 {
                // `midpoint` was already forward-evaluated while constructing the
                // adaptive witness. Reuse that exact source point; the check below
                // still evaluates the interpolated target chart at the midpoint,
                // which is the independent chord-fit condition.
                midpoint.2
            } else {
                let Some(source_uv) = finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
                    geometry_budget.ctx,
                    source_pcurve,
                    parameter,
                ))?
                else {
                    return Ok(false);
                };
                let mut source_point = if let Some(geometry) = source_geometry {
                    decoded_solved_surface_point_with_budget(
                        index,
                        source_surface,
                        geometry,
                        source_uv.u,
                        source_uv.v,
                        0,
                        geometry_budget,
                    )?
                } else {
                    None
                };
                if source_point.is_none() {
                    source_point = decoded_surface_point_inner_with_budget(
                        index,
                        source_surface,
                        source_uv.u,
                        source_uv.v,
                        0,
                        geometry_budget,
                    )?;
                }
                if source_point.is_none() {
                    source_point = finite_or_refusal(
                        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(
                            geometry_budget.ctx,
                        )
                        .within_work_slice(geometry_budget, |admission| {
                            model_curve_point_by_id(admission, index, curve, parameter)
                        }),
                    )?
                    .map(cadmpeg_ir::units::FinitePoint3::get);
                }
                let Some(source_point) = source_point else {
                    return Ok(false);
                };
                source_point
            };
            if let Some(contact) = blend_contact {
                if uv.v.to_bits()
                    == blend_support_section_boundary_with_index_and_budget(
                        index,
                        contact.blend,
                        contact.support_ordinal,
                        uv.u,
                        geometry_budget,
                    )?
                    .to_bits()
                    && blend_transfer_point_with_index(index, contact, uv.u, geometry_budget)?
                        .is_some_and(|target_point| {
                            Point3::distance(source_point, target_point) <= tolerance
                        })
                {
                    continue;
                }
            }
            if blend_boundary_spine_geometry_matches_with_index_and_budget(
                index,
                target_surface,
                uv,
                source_point,
                tolerance,
                geometry_budget,
            )? {
                continue;
            }
            let mut target_point = if let Some(geometry) = target_geometry {
                decoded_solved_surface_point_with_budget(
                    index,
                    target_surface,
                    geometry,
                    uv.u,
                    uv.v,
                    0,
                    geometry_budget,
                )?
            } else {
                None
            };
            if target_point.is_none() {
                target_point = decoded_surface_point_inner_with_budget(
                    index,
                    target_surface,
                    uv.u,
                    uv.v,
                    0,
                    geometry_budget,
                )?;
            }
            if !target_point.is_some_and(|target_point| {
                Point3::distance(source_point, target_point) <= tolerance
            }) {
                return Ok(false);
            }
        }
        Ok(true)
    })()?;
    if fits {
        samples.push(last);
        return Ok(Some(()));
    }
    if depth >= 16 {
        return Ok(None);
    }
    let Some(()) = append_transferred_pcurve_segment_with_budget(
        index,
        transferred_pcurve_fit,
        &TransferSegment {
            first,
            last: midpoint,
            depth: depth + 1,
        },
        TransferOutput {
            samples,
            contact_seeds,
            blend_parameter_grids,
        },
        budget,
        geometry_budget,
    )?
    else {
        return Ok(None);
    };
    append_transferred_pcurve_segment_with_budget(
        index,
        transferred_pcurve_fit,
        &TransferSegment {
            first: midpoint,
            last,
            depth: depth + 1,
        },
        TransferOutput {
            samples,
            contact_seeds,
            blend_parameter_grids,
        },
        budget,
        geometry_budget,
    )
}

pub(super) fn surface_parameters_for_fit_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
    tolerance: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let wave_grids = BlendGrids::new();
    let mut blend_parameter_grids = LaneGrids::new(&wave_grids);
    surface_parameters_for_fit_with_index_and_budget_and_grid_cache(
        index,
        surface,
        point,
        seed,
        tolerance,
        geometry_budget,
        &mut blend_parameter_grids,
    )
}

fn surface_parameters_for_fit_with_index_and_budget_and_grid_cache(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface: &SurfaceId,
    point: Point3,
    seed: Option<Point2>,
    tolerance: f64,
    geometry_budget: &GeometryWorkBudget<'_>,
    blend_parameter_grids: &mut LaneGrids<'_>,
) -> Result<Option<Point2>, cadmpeg_core::decode::ResourceLimit> {
    let Some(carrier) = index.surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    match carrier.geometry.solved() {
        Some(SolvedSurfaceGeometry::Nurbs(nurbs)) => fit_nurbs_surface_parameter(
            geometry_budget.ctx,
            nurbs,
            point,
            seed,
            tolerance,
            geometry_budget,
        )
        .map(|parameter| parameter.map(FinitePoint2::get)),
        None => {
            if let Some(parameters) =
                super::revolution::axis_revolution_surface_parameters_with_index_and_budget(
                    index,
                    surface,
                    point,
                    seed,
                    tolerance,
                    geometry_budget,
                )?
            {
                return Ok(Some(parameters));
            }
            if let Some(parameters) =
                super::sweep::linear_sweep_surface_parameters_with_index_and_budget(
                    index,
                    surface,
                    point,
                    seed,
                    tolerance,
                    geometry_budget,
                )?
            {
                return Ok(Some(parameters));
            }
            let offset = match seed {
                // Continuation samples start with the previous branch-local
                // parameter. Retain the established global admission fallback
                // when that seed cannot be certified locally.
                Some(seed) => {
                    let local = refine_offset_surface_parameters_with_index_and_budget(
                        index,
                        surface,
                        point,
                        seed,
                        tolerance,
                        geometry_budget,
                    )?;
                    if local.is_some() {
                        local
                    } else {
                        offset_surface_parameters_with_tolerance_with_index_and_budget(
                            index,
                            surface,
                            point,
                            Some(seed),
                            Some(tolerance),
                            geometry_budget,
                        )?
                    }
                }
                None => offset_surface_parameters_with_tolerance_with_index_and_budget(
                    index,
                    surface,
                    point,
                    None,
                    Some(tolerance),
                    geometry_budget,
                )?,
            };
            if offset.is_some() {
                return Ok(offset);
            }
            if !blend_parameter_grids.contains(surface) {
                let grid = blend_surface_parameter_grid_with_index_and_budget(
                    index,
                    surface,
                    0,
                    geometry_budget,
                )?;

                blend_parameter_grids.insert(surface.clone(), grid);
            }
            let grid = blend_parameter_grids
                .get(surface)
                .map_or(BlendParameterGrid::Disabled, BlendParameterGrid::Provided);
            blend_surface_parameters_for_fit_with_grid_and_budget(
                index,
                surface,
                point,
                seed,
                tolerance,
                grid,
                geometry_budget,
            )
        }
        geometry => Ok(geometry
            .and_then(|geometry| {
                cadmpeg_ir::eval::analytic_surface_parameters_solved(geometry, point)
            })
            .map(Point2::from)),
    }
}

fn nurbs_surface_control_bounds(surface: &NurbsSurface) -> Option<([f64; 3], [f64; 3])> {
    if surface
        .pole_weights()
        .is_some_and(|weights| weights.iter().any(|weight| weight.get() <= 0.0))
    {
        return None;
    }
    let mut minimum = [f64::INFINITY; 3];
    let mut maximum = [f64::NEG_INFINITY; 3];
    for point in surface.poles() {
        let coordinates = [point.x, point.y, point.z];
        for axis in 0..3 {
            minimum[axis] = minimum[axis].min(coordinates[axis]);
            maximum[axis] = maximum[axis].max(coordinates[axis]);
        }
    }
    Some((minimum, maximum))
}

fn point_outside_nurbs_control_bounds(
    point: Point3,
    tolerance: cadmpeg_ir::scalar::PositiveReal,
    bounds: ([f64; 3], [f64; 3]),
) -> bool {
    if !point.is_finite() {
        return false;
    }
    let tolerance = tolerance.get();
    let coordinates = [point.x, point.y, point.z];
    let distance = (0..3)
        .map(|axis| {
            if coordinates[axis] < bounds.0[axis] {
                bounds.0[axis] - coordinates[axis]
            } else if coordinates[axis] > bounds.1[axis] {
                coordinates[axis] - bounds.1[axis]
            } else {
                0.0
            }
        })
        .fold(0.0_f64, f64::hypot);
    distance.is_finite() && distance > tolerance
}

/// Complete tolerant edge intersections into procedural curves and annotations.
pub(crate) fn attach_tolerant_edge_intersections_with_budget(
    ir: &mut CadIr,
    graph: &Graph,
    edges: &BTreeMap<u32, EdgeId>,
    (scope, source_stream): (&XtIdScope, &cadmpeg_ir::annotations::StreamHandle),
    annotations: &mut AnnotationBuilder,
    geometry_budget: &GeometryWorkBudget<'_>,
    profiles: XtProfiles<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    // This scope appends carriers and preserves their identity and construction links.
    let mut procedural_admission =
        cadmpeg_ir::document::procedural::ProceduralAdmission::new(&ir.geometry);

    let candidates = {
        struct Probe<'a> {
            edge: usize,
            surface: &'a SurfaceId,
            point: Point3,
            tolerance: f64,
            outside: bool,
        }
        impl<'a> Probe<'a> {
            fn key(&self) -> (&'a SurfaceId, [u64; 3], u64) {
                (
                    self.surface,
                    [
                        self.point.x.to_bits(),
                        self.point.y.to_bits(),
                        self.point.z.to_bits(),
                    ],
                    self.tolerance.to_bits(),
                )
            }
        }
        let model_index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let mut probes = Vec::new();
        let mut nurbs_surface_bounds = BTreeMap::<&SurfaceId, Option<([f64; 3], [f64; 3])>>::new();
        let mut candidates = Vec::new();
        for (&xmt, edge_id) in edges {
            let Some(edge_fields) = graph.get(NodeKind::Edge, xmt).and_then(Node::edge_fields)
            else {
                continue;
            };
            let Some(first_fin) = graph
                .get_target(NodeKind::Fin, edge_fields.fin)
                .and_then(Node::fin_fields)
            else {
                continue;
            };
            if edge_fields.curve.is_some()
                || first_fin.curve_xmt.is_some()
                || first_fin.other.is_none_or(|target| u32::from(target) == 0)
            {
                continue;
            }
            let Some(second_fin) = graph
                .get_target(NodeKind::Fin, first_fin.other)
                .and_then(Node::fin_fields)
            else {
                continue;
            };
            if second_fin.other != edge_fields.fin
                || second_fin.edge.map(u32::from) != Some(xmt)
                || second_fin.curve_xmt.is_some()
            {
                continue;
            }
            let Some(edge) = model_index.edges(edge_id.as_str(), cadmpeg_ir::index::StandardIndex)
            else {
                continue;
            };
            let Some(edge_tolerance) = edge.tolerance else {
                continue;
            };
            let tolerance = edge_tolerance.get();
            if edge.curve().is_some() {
                continue;
            }
            let support = |fin_xmt: Option<crate::xmt::XmtTarget>| -> Result<Option<&SurfaceId>, cadmpeg_core::CodecError> {
                let Some(fin_xmt) = fin_xmt else {
                    return Ok(None);
                };
                let coedge_id: CoedgeId = scope.id_from_display_kind(
                    profiles.identity.kind(XtIdentityKind::Coedge),
                    u32::from(fin_xmt),
                )?;
                let Some(coedge) = model_index.coedges(coedge_id.as_str(), cadmpeg_ir::index::StandardIndex) else {
                    return Ok(None);
                };
                if &coedge.edge != edge_id {
                    return Ok(None);
                }
                let Some(loop_) = model_index.loops(coedge.owner_loop.as_str(), cadmpeg_ir::index::StandardIndex) else {
                    return Ok(None);
                };
                Ok(model_index.faces(loop_.face.as_str(), cadmpeg_ir::index::StandardIndex).map(|face| &face.surface))
            };
            let Some(first_support) = support(edge_fields.fin)? else {
                continue;
            };
            let Some(second_support) = support(first_fin.other)? else {
                continue;
            };
            if first_support == second_support {
                continue;
            }
            let endpoint =
                |vertex_id: &VertexId| -> Result<_, cadmpeg_core::decode::ResourceLimit> {
                    let Some(vertex) =
                        model_index.vertices(vertex_id.as_str(), cadmpeg_ir::index::StandardIndex)
                    else {
                        return Ok(None);
                    };
                    Ok(model_index
                        .points(vertex.point.as_str(), cadmpeg_ir::index::StandardIndex)
                        .map(|point| point.position().get()))
                };
            let (Some(start_vertex), Some(end_vertex)) = (edge.start(), edge.end()) else {
                continue;
            };
            let (Some(start), Some(end)) = (endpoint(start_vertex)?, endpoint(end_vertex)?) else {
                continue;
            };
            let endpoints = [start, end];
            let supports = [first_support, second_support];
            for surface in &supports {
                for point in &endpoints {
                    let outside_nurbs_bounds = if let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) =
                        model_index
                            .surfaces(surface.as_str(), cadmpeg_ir::index::StandardIndex)
                            .and_then(|carrier| carrier.geometry.solved())
                    {
                        let bounds_key = *surface;

                        let bounds = nurbs_surface_bounds
                            .entry(bounds_key)
                            .or_insert_with(|| nurbs_surface_control_bounds(nurbs));
                        bounds.as_ref().is_some_and(|bounds| {
                            point_outside_nurbs_control_bounds(
                                *point,
                                cadmpeg_ir::scalar::PositiveReal::from_assigned_length(
                                    edge_tolerance,
                                ),
                                *bounds,
                            )
                        })
                    } else {
                        false
                    };
                    probes.push(Probe {
                        edge: candidates.len(),
                        surface,
                        point: *point,
                        tolerance,
                        outside: outside_nurbs_bounds,
                    });
                }
            }
            candidates.push((
                xmt,
                edge_id.clone(),
                [supports[0].clone(), supports[1].clone()],
                endpoints,
                tolerance,
            ));
        }
        let mut results = (vec![true; candidates.len()], BTreeMap::new());
        boundary_attempts(
            (&probes, cadmpeg_core::parallelism()),
            (geometry_budget, &WorkBudget::new(0)),
            &mut results,
            |(valid, fits), probe| {
                if !valid[probe.edge] {
                    return false;
                }
                if let Some(&known) = fits.get(&probe.key()) {
                    valid[probe.edge] = known;
                    return false;
                }
                true
            },
            (
                |probe: &_| {
                    [
                        is_blend_surface(&model_index, probe.surface).then_some(probe.surface),
                        None,
                    ]
                },
                |grids, surface| {
                    grids.contains_key(surface)
                        || geometry_budget
                            .blend_frame_cache()
                            .borrow()
                            .has_surface_warm(surface)
                },
            ),
            |probe, work, _, grids| {
                if probe.outside {
                    return Ok(false);
                }
                let Some(uv) = surface_parameters_for_fit_with_index_and_budget_and_grid_cache(
                    &model_index,
                    probe.surface,
                    probe.point,
                    None,
                    probe.tolerance,
                    work,
                    grids,
                )?
                else {
                    return Ok(false);
                };
                let support = decoded_surface_point_inner_with_budget(
                    &model_index,
                    probe.surface,
                    uv.u,
                    uv.v,
                    0,
                    work,
                )?;
                Ok(support.is_some_and(|point| probe.point.distance(point) <= probe.tolerance))
            },
            |(valid, fits), probe, fits_surface| {
                fits.insert(probe.key(), fits_surface);
                valid[probe.edge] = fits_surface;
            },
        )?;
        candidates
            .into_iter()
            .zip(results.0)
            .filter_map(|(candidate, valid)| valid.then_some(candidate))
            .collect::<Vec<_>>()
    };

    if candidates.is_empty() {
        return Ok(());
    }
    let mut edge_slots = Lookup::default();
    for (slot, edge) in ir.geometry.edges.iter().enumerate() {
        edge_slots.entry(edge.id.clone()).or_insert(slot);
    }
    for (xmt, edge_id, supports, endpoints, tolerance) in candidates {
        let Ok(admitted_intersection) =
            cadmpeg_ir::geometry::intersection_curves::TolerantIntersectionConstruction::try_new(
                supports, endpoints, tolerance,
            )
        else {
            continue;
        };
        let curve_id: CurveId = scope
            .id_from_display_kind(profiles.identity.kind(XtIdentityKind::TolerantCurve), xmt)?;
        let procedural_id: ProceduralCurveId = scope.id_from_display_kind(
            profiles.identity.kind(XtIdentityKind::TolerantIntersection),
            xmt,
        )?;
        let procedural = ProceduralCurve::new(
            procedural_id.clone(),
            ProceduralCurveDefinition::TolerantIntersection {
                construction: admitted_intersection,
                parameterization: None,
                cache: None,
            },
        );
        let Some(edge) = edge_slots
            .get(&edge_id)
            .and_then(|&slot| ir.geometry.edges.get_mut(slot))
        else {
            continue;
        };
        edge.set_curve(Some(curve_id.clone()))
            .map_err(cadmpeg_core::CodecError::malformed)?;
        annotations
            .derived(&edge_id, "curve")
            .map_err(cadmpeg_core::CodecError::from)?;
        if let Some(node) = graph.get(NodeKind::Edge, xmt) {
            annotations.note(
                &curve_id,
                source_stream,
                cadmpeg_core::decode::u64_from_index(node.pos()),
                Some(
                    profiles
                        .annotation
                        .label(XtAnnotationSite::TolerantEdgeIntersection),
                ),
            );
            annotations.note(
                &procedural_id,
                source_stream,
                cadmpeg_core::decode::u64_from_index(node.pos()),
                Some(
                    profiles
                        .annotation
                        .label(XtAnnotationSite::TolerantEdgeIntersection),
                ),
            );
        }
        annotations
            .derived(&curve_id, "geometry")
            .map_err(cadmpeg_core::CodecError::from)?;
        annotations
            .derived(&procedural_id, "definition")
            .map_err(cadmpeg_core::CodecError::from)?;

        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: curve_id.clone(),
            geometry: CurveGeometry::Procedural {
                construction: procedural_id.clone(),
                cache: None,
            },
            source_object: None,
        });

        let _attached = procedural_admission.add_curve(&mut ir.geometry, &curve_id, procedural)?;
    }
    Ok(())
}

/// Return whether a pcurve matches its edge endpoints within the fit tolerance.
pub fn pcurve_matches_edge_range_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    edge_id: &EdgeId,
    surface_id: &SurfaceId,
    geometry: &PcurveGeometry,
    parameter_range: Option<[f64; 2]>,
    fit_tolerance: Option<f64>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let Some(coincident_surface) = pcurve_surface_endpoints_with_index_and_budget(
        index,
        surface_id,
        geometry,
        parameter_range,
        geometry_budget,
    )?
    else {
        return Ok(false);
    };
    pcurve_matches_edge_endpoints_with_index(index, edge_id, coincident_surface, fit_tolerance)
}

pub(super) fn pcurve_surface_endpoints_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    surface_id: &SurfaceId,
    geometry: &PcurveGeometry,
    parameter_range: Option<[f64; 2]>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<Option<[Point3; 2]>, cadmpeg_core::decode::ResourceLimit> {
    let Some([t0, t1]) = parameter_range.or_else(|| pcurve_parameter_range(geometry)) else {
        return Ok(None);
    };
    let (Some(first_uv), Some(second_uv)) = (
        finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
            geometry_budget.ctx,
            geometry,
            t0,
        ))?,
        finite_or_refusal(cadmpeg_ir::eval::decode::pcurve_uv(
            geometry_budget.ctx,
            geometry,
            t1,
        ))?,
    ) else {
        return Ok(None);
    };
    let Some(first) = decoded_surface_point_inner_with_budget(
        index,
        surface_id,
        first_uv.u,
        first_uv.v,
        0,
        geometry_budget,
    )?
    else {
        return Ok(None);
    };
    let Some(second) = decoded_surface_point_inner_with_budget(
        index,
        surface_id,
        second_uv.u,
        second_uv.v,
        0,
        geometry_budget,
    )?
    else {
        return Ok(None);
    };
    Ok(Some([first, second]))
}

fn pcurve_matches_edge_endpoints_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    edge_id: &EdgeId,
    coincident_surface: [Point3; 2],
    fit_tolerance: Option<f64>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let Some((edge_endpoints, edge_allowance)) =
        pcurve_edge_endpoint_contract_with_index(index, edge_id)?
    else {
        return Ok(false);
    };
    Ok(pcurve_matches_edge_endpoint_contract(
        coincident_surface,
        edge_endpoints,
        edge_allowance,
        fit_tolerance,
    ))
}

pub(super) fn pcurve_edge_endpoint_contract_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    edge_id: &EdgeId,
) -> Result<Option<([Point3; 2], f64)>, cadmpeg_core::decode::ResourceLimit> {
    let Some(edge) = index.edges(edge_id.as_str(), cadmpeg_ir::index::StandardIndex) else {
        return Ok(None);
    };
    let vertex = |id: &VertexId| -> Result<_, cadmpeg_core::decode::ResourceLimit> {
        let Some(vertex) = index.vertices(id.as_str(), cadmpeg_ir::index::StandardIndex) else {
            return Ok(None);
        };
        let Some(point) = index.points(vertex.point.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            return Ok(None);
        };
        Ok(Some((point.position().get(), vertex.tolerance)))
    };
    let (Some(start_vertex), Some(end_vertex)) = (edge.start(), edge.end()) else {
        return Ok(None);
    };
    let (Some((start, start_tolerance)), Some((end, end_tolerance))) =
        (vertex(start_vertex)?, vertex(end_vertex)?)
    else {
        return Ok(None);
    };
    let allowance = [edge.tolerance, start_tolerance, end_tolerance]
        .into_iter()
        .flatten()
        .map(cadmpeg_ir::scalar::PositiveLength::get)
        .fold(0.0_f64, f64::max);
    Ok(Some(([start, end], allowance)))
}

/// Return the serialized endpoint witnesses of a charted linear intersection
/// carrier. Other curve forms do not provide this prefilter proof.
pub fn linear_nurbs_curve_endpoint_witness_with_index(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    curve_id: &CurveId,
) -> Option<[Point3; 2]> {
    let curve = index.curves(curve_id.as_str(), cadmpeg_ir::index::StandardIndex)?;
    let Some(SolvedCurveGeometry::Nurbs(curve)) = curve.geometry.solved() else {
        return None;
    };
    let (Some(first_knot), Some(last_knot)) = (curve.knots().first(), curve.knots().last()) else {
        return None;
    };
    if curve.degree() != 1
        || curve.periodic()
        || matches!(
            curve.pole_rows(),
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { .. }
        )
        || first_knot.to_bits() != curve.knots()[1].to_bits()
        || curve.knots()[curve.knots().len() - 2].to_bits() != last_knot.to_bits()
    {
        return None;
    }
    let last_index = curve.pole_count().checked_sub(1)?;
    let (Some(first), Some(last)) = (
        curve.pole_rows().point_at(0),
        curve.pole_rows().point_at(last_index),
    ) else {
        return None;
    };
    Some([first.get(), last.get()])
}

pub(super) fn pcurve_matches_edge_endpoint_contract(
    coincident_surface: [Point3; 2],
    edge_endpoints: [Point3; 2],
    edge_allowance: f64,
    fit_tolerance: Option<f64>,
) -> bool {
    let allowance = [Some(edge_allowance), fit_tolerance]
        .into_iter()
        .flatten()
        .fold(0.0_f64, f64::max);
    (Point3::distance(coincident_surface[0], edge_endpoints[0]) <= allowance
        && Point3::distance(coincident_surface[1], edge_endpoints[1]) <= allowance)
        || (Point3::distance(coincident_surface[0], edge_endpoints[1]) <= allowance
            && Point3::distance(coincident_surface[1], edge_endpoints[0]) <= allowance)
}

/// The result of evaluating a pcurve's ends through its support surface
/// against the ends of an edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum PcurveEndpointCheck {
    /// Both ends reach the edge vertices within the endpoint allowance.
    Matched([Point3; 2]),
    /// The ends evaluate and miss the edge vertices.
    Mismatched,
    /// The support surface or the pcurve does not evaluate at the ends.
    Unevaluated,
}

/// Evaluate a pcurve's ends through its support surface and compare them with
/// the ends of an edge. The ends match within the edge, vertex, and pcurve fit
/// tolerances, and at least within the modeller linear precision. On a blend
/// support the allowance adds the effective tolerance of the blend spine,
/// which bounds the evaluated blend surface.
///
/// # Errors
///
/// Returns [`cadmpeg_core::decode::ResourceLimit`] when a bounded evaluation
/// refuses to continue.
pub(crate) fn pcurve_endpoint_check_with_index_and_budget(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    edge_id: &EdgeId,
    surface_id: &SurfaceId,
    geometry: &PcurveGeometry,
    parameter_range: Option<[f64; 2]>,
    fit_tolerance: Option<f64>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<PcurveEndpointCheck, cadmpeg_core::decode::ResourceLimit> {
    let Some(coincident_surface) = pcurve_surface_endpoints_with_index_and_budget(
        index,
        surface_id,
        geometry,
        parameter_range,
        geometry_budget,
    )?
    else {
        return Ok(PcurveEndpointCheck::Unevaluated);
    };
    let allowance = blend_spine_cache_fit_tolerance_with_index(
        index,
        surface_id,
        fit_tolerance.map_or(LINEAR_RESOLUTION_MM, |tolerance| {
            tolerance.max(LINEAR_RESOLUTION_MM)
        }),
    );
    Ok(
        if pcurve_matches_edge_endpoints_with_index(
            index,
            edge_id,
            coincident_surface,
            Some(allowance),
        )? {
            PcurveEndpointCheck::Matched(coincident_surface)
        } else {
            PcurveEndpointCheck::Mismatched
        },
    )
}

/// Whether the ends of a pcurve on the blend `surface_id` reach the edge
/// vertices within the endpoint allowance of
/// [`pcurve_endpoint_check_with_index_and_budget`], and miss them within the
/// allowance without the effective tolerance of the blend spine.
///
/// # Errors
///
/// Returns [`cadmpeg_core::decode::ResourceLimit`] when a bounded evaluation
/// refuses to continue.
pub(crate) fn pcurve_ends_need_blend_spine_tolerance(
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    edge_id: &EdgeId,
    surface_id: &SurfaceId,
    geometry: &PcurveGeometry,
    parameter_range: Option<[f64; 2]>,
    fit_tolerance: Option<f64>,
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let without_spine = fit_tolerance.map_or(LINEAR_RESOLUTION_MM, |tolerance| {
        tolerance.max(LINEAR_RESOLUTION_MM)
    });
    let with_spine = blend_spine_cache_fit_tolerance_with_index(index, surface_id, without_spine);
    if with_spine <= without_spine {
        return Ok(false);
    }
    let Some(coincident_surface) = pcurve_surface_endpoints_with_index_and_budget(
        index,
        surface_id,
        geometry,
        parameter_range,
        geometry_budget,
    )?
    else {
        return Ok(false);
    };
    Ok(pcurve_matches_edge_endpoints_with_index(
        index,
        edge_id,
        coincident_surface,
        Some(with_spine),
    )? && !pcurve_matches_edge_endpoints_with_index(
        index,
        edge_id,
        coincident_surface,
        Some(without_spine),
    )?)
}

/// One FIN pcurve whose ends topology projection did not admit: the support
/// surface did not evaluate at them, or the ends missed the edge vertices over
/// a blend whose check reads an intersection lane that requires completion.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DeferredFinPcurve {
    /// Coedge of the FIN.
    pub(crate) coedge: CoedgeId,
    /// Edge of the FIN.
    pub(crate) edge: EdgeId,
    /// Surface of the FIN's face, which is also the `SP_CURVE` surface.
    pub(crate) support: SurfaceId,
    /// Parameter-space curve of the `SP_CURVE`.
    pub(crate) pcurve: PcurveId,
    /// Interval that the endpoint check evaluates.
    pub(crate) witness_range: Option<[f64; 2]>,
    /// Interval of the coedge use.
    pub(crate) use_range: Option<[f64; 2]>,
    /// Whether the ends missed the edge vertices before lane completion.
    pub(crate) missed_before_completion: bool,
}

/// The use counts of one deferred FIN pcurve pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct DeferredFinAttachment {
    /// Uses that attach by the FIN reference alone.
    pub(crate) assumed: usize,
    /// Uses whose ends evaluate and miss the edge vertices.
    pub(crate) rejected: usize,
}

/// Attach the deferred FIN pcurves after the support surfaces of the stream
/// are complete.
///
/// A pcurve whose ends reach the edge vertices attaches. A pcurve whose ends
/// evaluate and miss the vertices stays unattached. A pcurve whose support
/// still does not evaluate attaches by the FIN reference alone. A coedge that
/// holds a pcurve use keeps it. Each check takes a slice of
/// [`MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK`] under the blend-frame cache of
/// `geometry_budget`.
///
/// # Errors
///
/// Returns [`cadmpeg_core::CodecError`] when a bounded evaluation refuses to
/// continue or a use range is not ordered.
#[cfg(test)]
pub(crate) fn attach_deferred_fin_pcurves_with_budget(
    ir: &mut CadIr,
    deferred: &[DeferredFinPcurve],
    geometry_budget: &GeometryWorkBudget<'_>,
) -> Result<DeferredFinAttachment, cadmpeg_core::CodecError> {
    attach_deferred_fin_pcurves_with_budget_and_workers_and_solves(
        ir,
        deferred,
        geometry_budget,
        1,
        None,
    )
}

/// Attach deferred FIN pcurves using at most `workers` threads.
pub(crate) fn attach_deferred_fin_pcurves_with_budget_and_workers_and_solves(
    ir: &mut CadIr,
    deferred: &[DeferredFinPcurve],
    geometry_budget: &GeometryWorkBudget<'_>,
    workers: usize,
    solves: Option<&crate::xt::emitted::replay_solves::ReplaySolves>,
) -> Result<DeferredFinAttachment, cadmpeg_core::CodecError> {
    use crate::xt::carrier::blend::rail_inputs;
    use crate::xt::emitted::replay_solves::CompactInputKey;
    use cadmpeg_ir::index::FastBuildHasher;
    use std::collections::HashMap;

    let mut outcome = DeferredFinAttachment::default();
    if deferred.is_empty() {
        return Ok(outcome);
    }
    let mut attached = Vec::new();
    {
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
        let mut candidates = Vec::new();
        for candidate in deferred {
            let Some(coedge) =
                index.coedges(candidate.coedge.as_str(), cadmpeg_ir::index::StandardIndex)
            else {
                continue;
            };
            if !coedge.pcurves.is_empty() {
                continue;
            }
            let Some(carrier) =
                index.pcurves(candidate.pcurve.as_str(), cadmpeg_ir::index::StandardIndex)
            else {
                continue;
            };
            candidates.push((candidate, carrier));
        }
        let checks = if let Some(solves) = solves {
            type EndpointCheckMiss<'c> = (
                usize,
                &'c EdgeId,
                &'c SurfaceId,
                &'c cadmpeg_ir::geometry::pcurve::Pcurve,
                Option<[f64; 2]>,
                Option<CompactInputKey>,
            );
            let mut blend_surfaces: std::collections::HashSet<&SurfaceId, FastBuildHasher> =
                std::collections::HashSet::with_hasher(FastBuildHasher::default());
            for &(candidate, _) in &candidates {
                if is_blend_surface(&index, &candidate.support) {
                    blend_surfaces.insert(&candidate.support);
                }
            }
            let settled = if blend_surfaces.is_empty() {
                rail_inputs::Samples::with_hasher(FastBuildHasher::default())
            } else {
                rail_inputs::settled_blend_points_for_surfaces(ir, &index, &blend_surfaces)
            };
            let mut support_prefixes: HashMap<
                &SurfaceId,
                Option<CompactInputKey>,
                FastBuildHasher,
            > = HashMap::with_hasher(FastBuildHasher::default());
            let mut results: Vec<Option<PcurveEndpointCheck>> = vec![None; candidates.len()];
            let mut misses: Vec<EndpointCheckMiss<'_>> = Vec::new();
            for (slot, &(candidate, carrier)) in candidates.iter().enumerate() {
                let prefix = *support_prefixes
                    .entry(&candidate.support)
                    .or_insert_with(|| {
                        rail_inputs::support_compact_key(&index, &settled, &candidate.support)
                    });
                let key = prefix.and_then(|mut key| {
                    key.pcurve(&carrier.geometry)?;
                    match candidate.witness_range {
                        Some(range) => {
                            key.add([1].into_iter())?;
                            key.numbers(&range)?;
                        }
                        None => {
                            key.add([0].into_iter())?;
                        }
                    }
                    Some(key)
                });
                if let Some(ref key) = key {
                    if let Some(super::super::emitted::replay_solves::MemoHit(endpoints)) =
                        solves.lookup_fin_endpoint(geometry_budget.ctx, key)
                    {
                        let check = match endpoints {
                            None => PcurveEndpointCheck::Unevaluated,
                            Some(coincident_surface) => {
                                let allowance = blend_spine_cache_fit_tolerance_with_index(
                                    &index,
                                    &candidate.support,
                                    carrier
                                        .fit_tolerance()
                                        .map_or(LINEAR_RESOLUTION_MM, |tolerance| {
                                            tolerance.get().max(LINEAR_RESOLUTION_MM)
                                        }),
                                );
                                if pcurve_matches_edge_endpoints_with_index(
                                    &index,
                                    &candidate.edge,
                                    coincident_surface,
                                    Some(allowance),
                                )? {
                                    PcurveEndpointCheck::Matched(coincident_surface)
                                } else {
                                    PcurveEndpointCheck::Mismatched
                                }
                            }
                        };
                        results[slot] = Some(check);
                        continue;
                    }
                }
                misses.push((
                    slot,
                    &candidate.edge,
                    &candidate.support,
                    carrier,
                    candidate.witness_range,
                    key,
                ));
            }
            if !misses.is_empty() {
                let mut miss_checks = Vec::new();
                boundary_attempts_with_speculation(
                    (&misses, workers),
                    (geometry_budget, &WorkBudget::new(0)),
                    &mut miss_checks,
                    |_, _| true,
                    (
                        (
                            |&(_, _, support, _, _, _)| {
                                [is_blend_surface(&index, support).then_some(support), None]
                            },
                            |_, surface| {
                                geometry_budget
                                    .blend_frame_cache()
                                    .borrow()
                                    .has_surface_warm(surface)
                            },
                        ),
                        (solves.next_fin_dispatch_shift(), &|item| {
                            item.5
                                .as_ref()
                                .is_some_and(|key| solves.is_fin_endpoint_running(key))
                        }),
                    ),
                    |&(_, edge, support, carrier, parameter_range, key), work, _, _| {
                        let endpoints = solves.fin_endpoint(work.ctx, key, || {
                            pcurve_surface_endpoints_with_index_and_budget(
                                &index,
                                support,
                                &carrier.geometry,
                                parameter_range,
                                &work.phase(MAX_FIN_PCURVE_CHECK_GEOMETRY_WORK),
                            )
                        })?;
                        let Some(coincident_surface) = endpoints else {
                            return Ok(PcurveEndpointCheck::Unevaluated);
                        };
                        let allowance = blend_spine_cache_fit_tolerance_with_index(
                            &index,
                            support,
                            carrier
                                .fit_tolerance()
                                .map_or(LINEAR_RESOLUTION_MM, |tolerance| {
                                    tolerance.get().max(LINEAR_RESOLUTION_MM)
                                }),
                        );
                        Ok(
                            if pcurve_matches_edge_endpoints_with_index(
                                &index,
                                edge,
                                coincident_surface,
                                Some(allowance),
                            )? {
                                PcurveEndpointCheck::Matched(coincident_surface)
                            } else {
                                PcurveEndpointCheck::Mismatched
                            },
                        )
                    },
                    |miss_checks, &(slot, _, _, _, _, _), check| miss_checks.push((slot, check)),
                )?;
                for (slot, check) in miss_checks {
                    results[slot] = Some(check);
                }
            }
            results.into_iter().flatten().collect::<Vec<_>>()
        } else {
            let tasks: Vec<_> = candidates
                .iter()
                .map(|&(candidate, carrier)| {
                    (
                        (),
                        &candidate.edge,
                        &candidate.support,
                        carrier,
                        candidate.witness_range,
                    )
                })
                .collect();
            check_fin_endpoints_with_workers(&index, &tasks, geometry_budget, workers)?
        };
        for ((candidate, _), check) in candidates.into_iter().zip(checks) {
            match check {
                PcurveEndpointCheck::Matched(_) => attached.push(candidate),
                PcurveEndpointCheck::Mismatched => outcome.rejected += 1,
                PcurveEndpointCheck::Unevaluated if candidate.missed_before_completion => {
                    outcome.rejected += 1;
                }
                PcurveEndpointCheck::Unevaluated => {
                    outcome.assumed += 1;
                    attached.push(candidate);
                }
            }
        }
    }
    if attached.is_empty() {
        return Ok(outcome);
    }
    let mut coedges = Lookup::<_, Vec<_>>::default();
    for coedge in ir.geometry.coedges.iter_mut().rev() {
        if coedge.pcurves.is_empty() {
            coedges
                .entry(&coedge.id)
                .or_default()
                .push(&mut coedge.pcurves);
        }
    }
    for candidate in attached {
        let parameter_range = candidate
            .use_range
            .map(cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new)
            .transpose()
            .map_err(cadmpeg_core::CodecError::malformed)?;
        if let Some(uses) = coedges.get_mut(&candidate.coedge).and_then(Vec::pop) {
            uses.push(cadmpeg_ir::topology::PcurveUse {
                pcurve: candidate.pcurve.clone(),
                isoparametric: None,
                parameter_range,
            });
        }
    }
    Ok(outcome)
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

/// Session-backed test entry point for exact-boundary pcurve completion.
#[cfg(any(test, feature = "test-support"))]
pub fn complete_exact_boundary_intersection_pcurves(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
) -> Result<(), cadmpeg_core::CodecError> {
    let transfer_budget = WorkBudget::new(MAX_EXACT_BOUNDARY_TRANSFER_SAMPLES);
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    let raises = CompletionLedger::default();
    complete_exact_boundary_intersection_pcurves_with_budget(
        ir,
        annotations,
        (0, &raises),
        &transfer_budget,
        &geometry_budget,
    )
}

/// Session-backed test entry point for tolerant edge intersection completion.
#[cfg(any(test, feature = "test-support"))]
pub fn attach_tolerant_edge_intersections(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    graph: &Graph,
    edges: &BTreeMap<u32, EdgeId>,
    (scope, source_stream): (&XtIdScope, &cadmpeg_ir::annotations::StreamHandle),
    annotations: &mut AnnotationBuilder,
    profiles: XtProfiles<'_>,
) -> Result<(), cadmpeg_core::CodecError> {
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    attach_tolerant_edge_intersections_with_budget(
        ir,
        graph,
        edges,
        (scope, source_stream),
        annotations,
        &geometry_budget,
        profiles,
    )
}

/// Session-backed test entry point for pcurve coincidence.
#[cfg(any(test, feature = "test-support"))]
pub fn coincident_pcurve_pair(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    surfaces: [&SurfaceId; 2],
    pcurves: [&PcurveGeometry; 2],
    range: [f64; 2],
    tolerance: cadmpeg_ir::scalar::NonNegativeReal,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    coincident_pcurve_pair_with_index(
        &index,
        surfaces,
        pcurves,
        range,
        tolerance,
        &geometry_budget,
    )
}

/// Session-backed test entry point for exact boundary pcurve construction.
#[cfg(any(test, feature = "test-support"))]
pub fn exact_boundary_pcurve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    curve: &CurveId,
    surface: &SurfaceId,
    endpoints: [Point3; 2],
    range: [f64; 2],
    tolerance: cadmpeg_ir::scalar::NonNegativeReal,
) -> Result<Option<PcurveGeometry>, cadmpeg_core::decode::ResourceLimit> {
    let index = cadmpeg_ir::index::ModelIndex::new_model_only(ir);
    let geometry_budget = GeometryWorkBudget::from_context(ctx, MAX_ADAPTIVE_GEOMETRY_WORK);
    exact_boundary_pcurve_with_index(
        &index,
        curve,
        surface,
        endpoints,
        range,
        tolerance,
        &geometry_budget,
    )
}

/// Session-backed test entry point that completes intersection pcurves from coedge incidence.
#[cfg(any(test, feature = "test-support"))]
pub fn complete_intersection_pcurves_from_coedge_incidence(ir: &mut CadIr) {
    ({
        let mut index = IntersectionIncidenceIndex::default();
        let affected_curves = index.index_stream(ir, IntersectionEntityStarts::default());
        index.complete_pcurves(ir, &affected_curves);
    });
}

#[cfg(test)]
mod tests;
