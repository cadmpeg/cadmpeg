// SPDX-License-Identifier: Apache-2.0
//! Face-local trimmed-surface projection.

use super::composite::{bounded_nurbs_for_curve_with_tolerance, CompositeIndex};
use super::geometry::{
    curve_is_line, linear_nurbs_parameters, planar_polyline_has_self_intersection,
    planar_polylines_intersect, plane_coordinates, source_object, BoundaryEndpoint,
    BoundaryVertexDerivation, BoundaryVertexSourceEndpoint, DeclaredInterval, ProjectionOutcome,
};
use super::nurbs_controls::{
    bezier_blends, bezier_span_count, BlendCheck, RefiningNet, MAX_BEZIER_BLENDS,
};
use super::{affine_parameter_map, pointer};
use crate::directory::{DirectoryEntry, UseFlag};
use crate::global::{ProjectedGlobal, RealPrecision};
use crate::loss::IgesLossCode;
use crate::parameter::{ParameterRecord, TokenValue};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::draft::{CommitSession, ModelDraft};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsError, NurbsPoles3};
use cadmpeg_ir::geometry::pcurve::PcurveMetadata;
use cadmpeg_ir::geometry::pcurve::{
    Pcurve, PcurveGeometry, PcurveNurbs, PcurveNurbsPoles, WeightedPole2,
};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    ProceduralSurface, RecordBounds, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, PointId, SurfaceId, VertexId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, Face, Loop, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::units::FinitePoint2;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::unknown::part::Cause;
use cadmpeg_ir::CadIr;
use std::cmp::Ordering;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

/// Endpoint clustering compares every endpoint pair of one boundary. A boundary
/// with more endpoints than this is not projected and reports a geometry loss.
// resource-cap: MAX_BOUNDARY_CLUSTER_ENDPOINTS = 4
pub(super) const MAX_BOUNDARY_CLUSTER_ENDPOINTS: usize = 16_384;

struct BoundarySegment {
    model_curve: Option<u32>,
    pcurves: Vec<u32>,
    sense: Sense,
    parameter_curves_authoritative: bool,
}

struct BoundaryDefinition {
    surface: u32,
    segments: Vec<BoundarySegment>,
}

struct ResolvedBoundarySegment {
    model_curve: Option<CurveId>,
    pcurves: Vec<CurveId>,
    sense: Sense,
    parameter_curves_authoritative: bool,
}

struct BoundaryItem {
    model_curve: Option<CurveId>,
    sense: Sense,
    parameter_curves_authoritative: bool,
    source_edge: Edge,
    start: FinitePoint3,
    end: FinitePoint3,
    pcurves: Vec<(PcurveGeometry, [f64; 2])>,
    pcurve_direction: PcurveDirection,
}

impl BoundaryItem {
    /// Whether the parameter-curve collection runs against the traversal of
    /// this item.
    fn pcurves_run_backward(&self) -> bool {
        self.pcurve_direction == PcurveDirection::ModelCurve
    }
}

/// The direction in which a parameter-curve collection composes the
/// model-space curve of its boundary item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PcurveDirection {
    /// The collection runs in the boundary traversal.
    Traversal,
    /// A `SENSE=2` collection runs in the direction of its model-space curve.
    ModelCurve,
    /// The collection does not compose the model-space curve.
    Disagrees,
}

#[derive(Debug)]
enum BoundaryEdgeSelectionError {
    MissingEndpoints,
    InvalidRange,
    Ambiguous,
    PcurveDisagreement,
    Resource(CodecError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BoundaryVertexClusterError {
    NonTransitive,
}

#[derive(Debug)]
enum BoundaryVertexCreationError {
    Cluster(BoundaryVertexClusterError),
    Resource(CodecError),
}

impl From<BoundaryVertexClusterError> for BoundaryVertexCreationError {
    fn from(error: BoundaryVertexClusterError) -> Self {
        Self::Cluster(error)
    }
}

impl From<CodecError> for BoundaryVertexCreationError {
    fn from(error: CodecError) -> Self {
        Self::Resource(error)
    }
}

#[derive(Debug, PartialEq)]
struct BoundaryVertexCluster {
    representative: FinitePoint3,
    members: Vec<usize>,
}

fn close(left: Point3, right: Point3, tolerance: f64) -> bool {
    tolerance.is_finite() && tolerance >= 0.0 && left.distance(right) <= tolerance
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct FaceTolerancePolicy {
    topology_sewing: f64,
}

impl FaceTolerancePolicy {
    fn from_global(global: &ProjectedGlobal, points: impl Iterator<Item = Point3>) -> Self {
        let carrier_agreement = global.minimum_resolution_mm();
        let coordinate_quantum = coordinate_quantum(global, points);
        Self {
            topology_sewing: carrier_agreement.max(coordinate_quantum),
        }
    }
}

fn coordinate_quantum(global: &ProjectedGlobal, points: impl Iterator<Item = Point3>) -> f64 {
    let magnitude = points.fold(0.0_f64, |magnitude, point| {
        magnitude
            .max(point.x.abs())
            .max(point.y.abs())
            .max(point.z.abs())
    });
    if magnitude > 0.0 {
        10.0_f64.powf(
            magnitude.log10().floor() - f64::from(global.single_precision_significance()) + 1.0,
        )
    } else {
        0.0
    }
}

fn point_order(left: Point3, right: Point3) -> Ordering {
    left.x
        .total_cmp(&right.x)
        .then_with(|| left.y.total_cmp(&right.y))
        .then_with(|| left.z.total_cmp(&right.z))
}

fn find_cluster_root(parents: &mut [usize], index: usize) -> Result<usize, CodecError> {
    let mut root = index;
    loop {
        let parent = *parents
            .get(root)
            .ok_or_else(|| CodecError::malformed("boundary cluster parent is out of range"))?;
        if parent == root {
            break;
        }
        root = parent;
    }
    let mut current = index;
    while current != root {
        let parent = parents
            .get_mut(current)
            .ok_or_else(|| CodecError::malformed("boundary cluster parent is out of range"))?;
        let next = *parent;
        *parent = root;
        current = next;
    }
    Ok(root)
}

fn cluster_boundary_positions(
    positions: &[FinitePoint3],
    tolerance: cadmpeg_ir::scalar::PositiveReal,
) -> Result<Vec<BoundaryVertexCluster>, BoundaryVertexCreationError> {
    let tolerance = tolerance.get();
    let mut parents: Vec<usize> = (0..positions.len()).collect();
    let mut sizes = vec![1_usize; positions.len()];
    for (left_index, left) in positions.iter().enumerate() {
        for (right_index, right) in positions.iter().enumerate().skip(left_index + 1) {
            if !close(left.get(), right.get(), tolerance) {
                continue;
            }
            let mut left_root = find_cluster_root(&mut parents, left_index)?;
            let mut right_root = find_cluster_root(&mut parents, right_index)?;
            if left_root != right_root {
                if sizes[left_root] < sizes[right_root] {
                    std::mem::swap(&mut left_root, &mut right_root);
                }
                sizes[left_root] += sizes[right_root];
                parents[right_root] = left_root;
            }
        }
    }
    let mut members_by_root = BTreeMap::<usize, Vec<usize>>::new();
    for index in 0..positions.len() {
        let root = find_cluster_root(&mut parents, index)?;

        let members = members_by_root.entry(root).or_default();

        members.push(index);
    }
    let mut clusters = Vec::new();

    for members in members_by_root.into_values() {
        if members.iter().enumerate().any(|(offset, left)| {
            members
                .iter()
                .skip(offset + 1)
                .any(|right| !close(positions[*left].get(), positions[*right].get(), tolerance))
        }) {
            return Err(BoundaryVertexClusterError::NonTransitive.into());
        }
        let representative = members
            .iter()
            .copied()
            .min_by(|left, right| {
                point_order(positions[*left].get(), positions[*right].get())
                    .then_with(|| left.cmp(right))
            })
            .map(|index| positions[index])
            .ok_or(BoundaryVertexClusterError::NonTransitive)?;
        clusters.push(BoundaryVertexCluster {
            representative,
            members,
        });
    }
    clusters.sort_by(|left, right| left.members[0].cmp(&right.members[0]));
    Ok(clusters)
}

#[cfg(test)]
fn create_boundary_vertices(
    candidate: &mut ModelDraft,
    stem: &crate::ids::Stem,
    source: (&str, usize),
    source_endpoints: &[BoundaryVertexSourceEndpoint],
    tolerance: cadmpeg_ir::scalar::PositiveReal,
    sequences: &mut super::geometry::SourceSequences,
    ctx: &DecodeContext<'_>,
) -> Result<(Vec<VertexId>, Vec<BoundaryVertexDerivation>), BoundaryVertexCreationError> {
    let mut recorded_points = Vec::new();
    let result = create_boundary_vertices_recording(
        candidate,
        stem,
        source,
        source_endpoints,
        tolerance,
        &mut recorded_points,
        ctx,
    )?;
    for (point_id, point_stem) in recorded_points {
        sequences.record_point(&point_id, &point_stem);
    }
    Ok(result)
}

fn create_boundary_vertices_recording(
    candidate: &mut ModelDraft,
    stem: &crate::ids::Stem,
    source: (&str, usize),
    source_endpoints: &[BoundaryVertexSourceEndpoint],
    tolerance: cadmpeg_ir::scalar::PositiveReal,
    recorded_points: &mut Vec<(PointId, crate::ids::Stem)>,
    ctx: &DecodeContext<'_>,
) -> Result<(Vec<VertexId>, Vec<BoundaryVertexDerivation>), BoundaryVertexCreationError> {
    let (source_entity, boundary) = source;
    let mut positions = Vec::new();
    positions.extend(source_endpoints.iter().map(|endpoint| endpoint.position));
    let clusters = cluster_boundary_positions(&positions, tolerance)?;
    let mut vertex_ids = Vec::new();
    vertex_ids.extend(std::iter::repeat_with(|| None).take(positions.len()));
    let mut derivations = Vec::new();
    for (index, cluster) in clusters.into_iter().enumerate() {
        let point_id = crate::ids::point(&stem.slot(boundary).slot(index));

        recorded_points.push((point_id.clone(), stem.clone()));
        let vertex_id = crate::ids::vertex(&stem.slot(boundary).slot(index));
        ctx.charge_entities(1, "iges_geometry_trimming")?;
        candidate.geometry_mut().points.push(Point::new(
            point_id.clone(),
            cluster.representative,
            None,
        ));
        ctx.charge_entities(1, "iges_geometry_trimming")?;
        candidate.geometry_mut().vertices.push(Vertex {
            id: vertex_id.clone(),
            point: point_id,
            tolerance: Some(
                cadmpeg_ir::scalar::PositiveLength::from_assigned_positive_real(tolerance),
            ),
        });
        let mut derivation_endpoints = Vec::new();
        for member in &cluster.members {
            let endpoint = &source_endpoints[*member];
            derivation_endpoints.push(BoundaryVertexSourceEndpoint {
                edge: endpoint.edge.clone(),
                endpoint: endpoint.endpoint,
                position: endpoint.position,
            });
        }
        derivations.push(BoundaryVertexDerivation {
            source_entity: source_entity.to_string(),
            vertex: vertex_id.clone(),
            representative: cluster.representative,
            tolerance: tolerance.get(),
            source_endpoints: derivation_endpoints,
        });
        for member in cluster.members {
            vertex_ids[member] = Some(vertex_id.clone());
        }
    }
    let mut result_ids = Vec::new();
    result_ids.extend(vertex_ids.into_iter().flatten());
    Ok((result_ids, derivations))
}

fn point_position(index: &ModelIndex<'_>, id: &VertexId) -> Option<FinitePoint3> {
    let vertex = index.vertices(id.as_str(), cadmpeg_ir::index::StandardIndex)?;
    index
        .points(vertex.point.as_str(), cadmpeg_ir::index::StandardIndex)
        .map(Point::position)
}

pub(super) struct PcurveSupport<'a> {
    pub(super) surface_id: &'a SurfaceId,
    pub(super) geometry: &'a SurfaceGeometry,
    pub(super) factor: f64,
}

#[derive(Clone, Copy)]
enum ProceduralSourceParameterMap {
    NotApplicable,
    Unavailable,
    Mapped((f64, f64, f64, f64)),
}

fn procedural_source_parameter_map(
    index: &ModelIndex<'_>,
    support: &PcurveSupport<'_>,
) -> ProceduralSourceParameterMap {
    let procedural = index.procedural_surface_for_surface(
        support.surface_id.as_str(),
        cadmpeg_ir::index::StandardIndex,
    );
    let procedural = match procedural.filter(|procedural| {
        matches!(
            procedural.definition(),
            ProceduralSurfaceDefinition::Extrusion(_) | ProceduralSurfaceDefinition::Revolution(_)
        )
    }) {
        Some(procedural) => Some(procedural),
        None => match support.geometry {
            SurfaceGeometry::Procedural { construction, .. } => {
                index.procedural_surfaces(construction.as_str(), cadmpeg_ir::index::StandardIndex)
            }
            SurfaceGeometry::Solved(_) => return ProceduralSourceParameterMap::NotApplicable,
        },
    };
    let Some(procedural) = procedural else {
        return ProceduralSourceParameterMap::Unavailable;
    };
    let directrix = match procedural.definition() {
        ProceduralSurfaceDefinition::Extrusion(definition) => definition.directrix(),
        ProceduralSurfaceDefinition::Revolution(definition) => definition.directrix(),
        _ => return ProceduralSourceParameterMap::Unavailable,
    };
    let directrix_is_line = index
        .curves(directrix.as_str(), cadmpeg_ir::index::StandardIndex)
        .is_some_and(curve_is_line);
    procedural_pcurve_parameter_map(procedural, directrix_is_line).map_or(
        ProceduralSourceParameterMap::Unavailable,
        ProceduralSourceParameterMap::Mapped,
    )
}

fn pcurve_parameter_map(
    source_map: ProceduralSourceParameterMap,
    support: &PcurveSupport<'_>,
) -> Option<(f64, f64, f64, f64)> {
    match source_map {
        ProceduralSourceParameterMap::Mapped(parameter_map) => {
            source_parameter_map_to_neutral(parameter_map, support.factor)
        }
        ProceduralSourceParameterMap::Unavailable => None,
        ProceduralSourceParameterMap::NotApplicable => match support.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)) => Some((1.0, 0.0, 1.0, 0.0)),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_)) => {
                Some((1.0 / support.factor, 0.0, 1.0, 0.0))
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_)) => {
                Some((1.0 / support.factor, 0.0, 1.0, 0.0))
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_)) => {
                Some((1.0 / support.factor, 0.0, 1.0 / support.factor, 0.0))
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_)) => {
                Some((1.0 / support.factor, 0.0, 1.0 / support.factor, 0.0))
            }
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_)) => {
                Some((1.0 / support.factor, 0.0, 1.0 / support.factor, 0.0))
            }
            SurfaceGeometry::Procedural { .. } => None,
            SurfaceGeometry::Solved(
                SolvedSurfaceGeometry::Polygonal(_)
                | SolvedSurfaceGeometry::Transformed(_)
                | SolvedSurfaceGeometry::Unknown { .. },
            ) => None,
        },
    }
}

fn source_parameter_map_to_neutral(
    (u_factor, u_offset, v_factor, v_offset): (f64, f64, f64, f64),
    length_factor_mm: f64,
) -> Option<(f64, f64, f64, f64)> {
    // A generic projected curve is length-scaled, but a procedural pcurve
    // stores source surface parameters. Remove that conversion before the
    // procedural map evaluates those parameters on the neutral surface.
    if !length_factor_mm.is_finite() || length_factor_mm <= 0.0 {
        return None;
    }
    let map = (
        u_factor / length_factor_mm,
        u_offset,
        v_factor / length_factor_mm,
        v_offset,
    );
    (map.0.is_finite() && map.1.is_finite() && map.2.is_finite() && map.3.is_finite())
        .then_some(map)
}

fn source_parameter_point_to_neutral(
    point: Point2,
    (u_factor, u_offset, v_factor, v_offset): (f64, f64, f64, f64),
    length_factor_mm: f64,
) -> Point2 {
    let source_u = point.u / length_factor_mm;
    let source_v = point.v / length_factor_mm;
    Point2::new(
        source_u.mul_add(u_factor, u_offset),
        source_v.mul_add(v_factor, v_offset),
    )
}

pub(super) fn pcurve_geometry(
    index: &ModelIndex<'_>,
    sequence: u32,
    support: &PcurveSupport<'_>,
    tolerance: Option<f64>,
    ctx: &DecodeContext<'_>,
    composite_index: Option<&CompositeIndex>,
) -> Result<Option<(PcurveGeometry, [f64; 2])>, super::composite::CompositeCurveError> {
    let curve_id = crate::ids::curve(&crate::ids::Stem::directory(sequence));
    pcurve_geometry_for_curve_id(index, &curve_id, support, tolerance, ctx, composite_index)
}

fn pcurve_geometry_for_curve_id(
    index: &ModelIndex<'_>,
    curve_id: &CurveId,
    support: &PcurveSupport<'_>,
    tolerance: Option<f64>,
    ctx: &DecodeContext<'_>,
    composite_index: Option<&CompositeIndex>,
) -> Result<Option<(PcurveGeometry, [f64; 2])>, super::composite::CompositeCurveError> {
    let Some((nurbs, range)) = bounded_nurbs_for_curve_with_tolerance(
        index.ir(),
        curve_id,
        tolerance,
        ctx,
        composite_index,
    )?
    else {
        return Ok(None);
    };
    let source_map = procedural_source_parameter_map(index, support);
    let source_parameter_map = match source_map {
        ProceduralSourceParameterMap::Mapped(parameter_map) => Some(parameter_map),
        ProceduralSourceParameterMap::NotApplicable | ProceduralSourceParameterMap::Unavailable => {
            None
        }
    };
    let Some((u_factor, u_offset, v_factor, v_offset)) = pcurve_parameter_map(source_map, support)
    else {
        return Ok(None);
    };
    let map_point = |point: FinitePoint3| -> Result<FinitePoint2, NurbsError> {
        let point = point.get();
        let mapped = source_parameter_map.map_or_else(
            || {
                Point2::new(
                    point.x.mul_add(u_factor, u_offset),
                    point.y.mul_add(v_factor, v_offset),
                )
            },
            |(u_factor, u_offset, v_factor, v_offset)| {
                source_parameter_point_to_neutral(
                    Point2::new(point.x, point.y),
                    (u_factor, u_offset, v_factor, v_offset),
                    support.factor,
                )
            },
        );
        FinitePoint2::new(mapped).ok_or_else(|| {
            NurbsError::Structure("control_points contains a non-finite point".into())
        })
    };
    let (degree, knots, poles, periodic) = nurbs.into_parts();
    let poles = match poles {
        NurbsPoles3::Polynomial { points } => {
            let mut mapped = Vec::new();
            for point in points {
                mapped.push(map_point(point)?);
            }
            PcurveNurbsPoles::Polynomial { points: mapped }
        }
        NurbsPoles3::Rational { points } => {
            let mut mapped = Vec::new();
            for pole in points {
                mapped.push(WeightedPole2 {
                    point: map_point(pole.point)?,
                    weight: pole.weight,
                });
            }
            PcurveNurbsPoles::Rational { points: mapped }
        }
    };
    let parameter_curve = PcurveNurbs::new(degree, knots, poles, periodic)?;
    Ok(Some((
        PcurveGeometry::Nurbs {
            nurbs: parameter_curve,
        },
        range,
    )))
}

type CollectedPcurvePieces = Vec<((PcurveGeometry, [f64; 2]), CurveId)>;

/// One reading of the parameter curves that a boundary curve composes.
struct PcurveCollection<'a, 'ir, 'c> {
    index: &'a ModelIndex<'ir>,
    support: &'a PcurveSupport<'a>,
    tolerance: Option<f64>,
    ctx: &'a DecodeContext<'c>,
    composite_index: Option<&'a CompositeIndex>,
    /// The pieces of each nested composite, with the deepest nesting at which
    /// they were read.
    collected: BTreeMap<CurveId, (usize, CollectedPcurvePieces)>,
}

impl PcurveCollection<'_, '_, '_> {
    fn collect(
        &mut self,
        curve_id: &CurveId,
        depth: usize,
    ) -> Result<Option<CollectedPcurvePieces>, super::composite::CompositeCurveError> {
        if depth > 64 {
            return Ok(None);
        }
        if let Some((_, pieces)) = self
            .collected
            .get(curve_id)
            .filter(|(collected_at, _)| depth <= *collected_at)
        {
            return Ok(Some(pieces.clone()));
        }
        let curve = self
            .index
            .curves(curve_id.as_str(), cadmpeg_ir::index::StandardIndex);
        let segments = match curve.and_then(|curve| curve.geometry.solved()) {
            Some(SolvedCurveGeometry::Composite { segments, .. }) => Some(segments),
            _ => None,
        };
        let pieces = match pcurve_geometry_for_curve_id(
            self.index,
            curve_id,
            self.support,
            self.tolerance,
            self.ctx,
            self.composite_index,
        ) {
            Ok(Some(resolved)) => vec![(resolved, curve_id.clone())],
            Err(error) if segments.is_none() => return Err(error),
            Ok(None) | Err(_) => {
                let Some(segments) = segments else {
                    return Ok(None);
                };
                let mut pieces = Vec::new();
                for segment in segments {
                    if !segment.same_sense {
                        return Ok(None);
                    }
                    let Some(child_pieces) = self.collect(&segment.curve, depth + 1)? else {
                        return Ok(None);
                    };
                    let count = pieces
                        .len()
                        .checked_add(child_pieces.len())
                        .ok_or_else(|| CodecError::malformed("IGES pcurve piece count overflow"))?;
                    super::composite::check_expansion(self.ctx, count, "iges_pcurve_pieces")?;
                    pieces.extend(child_pieces);
                }
                pieces
            }
        };
        if pieces.is_empty() {
            return Ok(None);
        }
        if segments.is_some() {
            super::composite::check_expansion(self.ctx, pieces.len(), "iges_pcurve_pieces")?;
        }
        if depth > 0 && segments.is_some() {
            self.collected
                .insert(curve_id.clone(), (depth, pieces.clone()));
        }
        Ok(Some(pieces))
    }
}

fn procedural_pcurve_parameter_map(
    procedural: &ProceduralSurface,
    directrix_is_line: bool,
) -> Option<(f64, f64, f64, f64)> {
    let Some([Some(carrier_start), Some(carrier_end), _, _]) =
        procedural.record_bounds().map(RecordBounds::get)
    else {
        return None;
    };
    let carrier_interval = [carrier_start, carrier_end];
    if carrier_interval[0] >= carrier_interval[1] {
        return None;
    }
    let mut u_map = (1.0, 0.0);
    let mut v_map = (1.0, 0.0);
    match procedural.definition() {
        ProceduralSurfaceDefinition::Extrusion(definition_payload) => {
            let parameter_interval = definition_payload.parameter_interval();
            {
                if directrix_is_line {
                    u_map = affine_parameter_map([0.0, 1.0], carrier_interval)?;
                } else if let Some(parameter_interval) = parameter_interval {
                    u_map = affine_parameter_map(parameter_interval.get(), carrier_interval)?;
                }
            }
        }
        ProceduralSurfaceDefinition::Revolution(definition_payload) => {
            let angular_interval = definition_payload.angular_interval().endpoints();
            let angular_parameter_interval = definition_payload
                .angular_parameter_interval()
                .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints);
            let parameter_interval = definition_payload
                .parameter_interval()
                .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints);
            let transposed = definition_payload.transposed();
            {
                let directrix_map = if directrix_is_line {
                    affine_parameter_map([0.0, 1.0], carrier_interval)?
                } else if let Some(parameter_interval) = parameter_interval {
                    affine_parameter_map(parameter_interval, carrier_interval)?
                } else {
                    (1.0, 0.0)
                };
                let angular_map = match angular_parameter_interval {
                    Some(parameter_interval) => {
                        affine_parameter_map(parameter_interval, angular_interval)?
                    }
                    None => (1.0, 0.0),
                };
                if *transposed {
                    u_map = angular_map;
                    v_map = directrix_map;
                } else {
                    u_map = directrix_map;
                    v_map = angular_map;
                }
            }
        }
        _ => return None,
    }
    Some((u_map.0, u_map.1, v_map.0, v_map.1))
}

fn native_sequence_from_id(id: &str, prefix: &str) -> Option<u32> {
    let suffix = id.strip_prefix(prefix)?;
    let end = suffix
        .bytes()
        .position(|byte| !byte.is_ascii_digit())
        .unwrap_or(suffix.len());
    (end > 0).then(|| suffix[..end].parse().ok())?
}

fn parameter_curve_carrier_id(
    sequence: u32,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
) -> Option<CurveId> {
    let entry = entries.get(&sequence).copied()?;
    let carrier_sequence = if entry.entity_type == 142 && entry.form == 0 {
        let carrier_sequence = records
            .get(&sequence)
            .and_then(|record| record.integer(3))
            .and_then(|value| u32::try_from(value).ok())
            .filter(|sequence| sequence % 2 == 1)?;
        carrier_sequence
    } else {
        sequence
    };
    Some(crate::ids::curve(&crate::ids::Stem::directory(
        carrier_sequence,
    )))
}

fn surface_parameter_bound_intervals(
    bounds: Option<[Option<f64>; 4]>,
    surface_id: &SurfaceId,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    precision: RealPrecision,
) -> Option<[Option<DeclaredInterval>; 4]> {
    let bounds = bounds?;
    let mut intervals = bounds.map(|bound| bound.map(|value| DeclaredInterval::around(value, 0.0)));
    let Some(sequence) = native_sequence_from_id(surface_id.as_str(), "iges:model:surface#D")
    else {
        return Some(intervals);
    };
    let Some(entry) = entries.get(&sequence).copied() else {
        return Some(intervals);
    };
    if entry.entity_type != 128 {
        return Some(intervals);
    }
    let Some(record) = records.get(&sequence).copied() else {
        return Some(intervals);
    };
    if let Some(declared) = super::surfaces::type128_parameter_bound_intervals(record, precision) {
        for (bound, declared) in intervals.iter_mut().zip(declared) {
            if bound.is_some() {
                *bound = Some(declared);
            }
        }
    }
    Some(intervals)
}

fn source_curve_control_intervals(
    index: &ModelIndex<'_>,
    curve_id: &CurveId,
    tables: (
        &BTreeMap<u32, &DirectoryEntry>,
        &BTreeMap<u32, &ParameterRecord>,
    ),
    precision: RealPrecision,
    factor: f64,
    active: &mut BTreeSet<CurveId>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<[DeclaredInterval; 3]>>, CodecError> {
    let (entries, records) = tables;
    let _nested = ctx.enter_nested("iges source curve intervals")?;
    if active.contains(curve_id) {
        return Ok(None);
    }
    let active_id = curve_id.clone();
    active.insert(active_id);
    let result = (|| -> Result<Option<Vec<[DeclaredInterval; 3]>>, CodecError> {
        let Some(curve) = index.curves(curve_id.as_str(), cadmpeg_ir::index::StandardIndex) else {
            return Ok(None);
        };
        if let Some(sequence) = native_sequence_from_id(curve_id.as_str(), "iges:model:curve#D") {
            let Some(entry) = entries.get(&sequence).copied() else {
                return Ok(None);
            };
            if entry.entity_type == 102 && entry.form == 0 {
                let Some(record) = records.get(&sequence).copied() else {
                    return Ok(None);
                };
                let Some(child_count) = record.count(1) else {
                    return Ok(None);
                };
                let mut child_ids = Vec::new();
                for offset in 0..child_count {
                    let Some(child_sequence) = offset
                        .checked_add(2)
                        .and_then(|index| record.integer(index))
                        .and_then(|value| u32::try_from(value).ok())
                    else {
                        return Ok(None);
                    };
                    let Some(child_id) =
                        parameter_curve_carrier_id(child_sequence, entries, records)
                    else {
                        return Ok(None);
                    };
                    child_ids.push(child_id);
                }
                let mut controls = Vec::new();
                for child_id in child_ids {
                    let Some(child) = source_curve_control_intervals(
                        index, &child_id, tables, precision, factor, active, ctx,
                    )?
                    else {
                        return Ok(None);
                    };

                    controls.extend(child);
                }
                return Ok((!controls.is_empty()).then_some(controls));
            }
        }
        match curve.geometry.solved() {
            Some(SolvedCurveGeometry::Composite { segments, .. }) => {
                let mut controls = Vec::new();
                for segment in segments {
                    let Some(child) = source_curve_control_intervals(
                        index,
                        &segment.curve,
                        tables,
                        precision,
                        factor,
                        active,
                        ctx,
                    )?
                    else {
                        return Ok(None);
                    };

                    controls.extend(child);
                }
                Ok((!controls.is_empty()).then_some(controls))
            }
            Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
                if (0..nurbs.pole_count()).any(|index| {
                    nurbs
                        .pole_rows()
                        .weight_at(index)
                        .is_some_and(|weight| weight <= 0.0)
                }) {
                    return Ok(None);
                }
                let exact = || -> Result<Vec<[DeclaredInterval; 3]>, CodecError> {
                    let mut controls = Vec::new();
                    for index in 0..nurbs.pole_count() {
                        let point = nurbs
                            .pole_rows()
                            .point_at(index)
                            .ok_or_else(|| CodecError::malformed("source curve pole is missing"))?
                            .get();
                        controls.push(
                            [point.x, point.y, point.z]
                                .map(|value| DeclaredInterval::around(value, 0.0)),
                        );
                    }
                    Ok(controls)
                };
                let Some(sequence) =
                    native_sequence_from_id(curve_id.as_str(), "iges:model:curve#D")
                else {
                    return Ok(Some(exact()?));
                };
                let Some(entry) = entries.get(&sequence).copied() else {
                    return Ok(Some(exact()?));
                };
                if entry.entity_type != 126 {
                    return Ok(Some(exact()?));
                }
                if entry.transform != 0 {
                    return Ok(None);
                }
                let Some(record) = records.get(&sequence).copied() else {
                    return Ok(None);
                };
                let Some(mut raw_controls) =
                    super::geometry::type126_declared_control_points(record, precision)
                else {
                    return Ok(None);
                };
                if raw_controls.len() != nurbs.pole_count() {
                    return Ok(None);
                }
                for control in &mut raw_controls {
                    *control = control.map(|value| value.scale(factor));
                }
                Ok(Some(raw_controls))
            }
            _ => Ok(None),
        }
    })();
    active.remove(curve_id);
    result
}

fn affine_parameter_interval(
    value: DeclaredInterval,
    factor: f64,
    offset: f64,
) -> Option<DeclaredInterval> {
    let mapped = if factor == 1.0 && offset == 0.0 {
        value
    } else {
        value
            .scale(factor)
            .add(DeclaredInterval::around(offset, 0.0))
    };
    mapped.is_finite().then_some(mapped)
}

fn parameter_interval_reaches_bounds(
    value: DeclaredInterval,
    lower: Option<DeclaredInterval>,
    upper: Option<DeclaredInterval>,
) -> bool {
    // A source real that reaches a support bound can represent the boundary
    // value. This is representation uncertainty, not a receiver tolerance;
    // an interval separated from either finite bound remains invalid.
    value.is_finite()
        && lower.is_none_or(|bound| bound.is_finite() && value.upper_bound() >= bound.lower_bound())
        && upper.is_none_or(|bound| bound.is_finite() && value.lower_bound() <= bound.upper_bound())
}

fn source_curve_control_polygon_within_bounds(
    index: &ModelIndex<'_>,
    curve_id: &CurveId,
    support: &PcurveSupport<'_>,
    bounds: Option<[Option<DeclaredInterval>; 4]>,
    tables: (
        &BTreeMap<u32, &DirectoryEntry>,
        &BTreeMap<u32, &ParameterRecord>,
    ),
    precision: RealPrecision,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let Some(bounds) = bounds else {
        return Ok(true);
    };
    let source_map = procedural_source_parameter_map(index, support);
    let Some((u_factor, u_offset, v_factor, v_offset)) = pcurve_parameter_map(source_map, support)
    else {
        return Ok(false);
    };
    let Some(controls) = source_curve_control_intervals(
        index,
        curve_id,
        tables,
        precision,
        support.factor,
        &mut BTreeSet::new(),
        ctx,
    )?
    else {
        return Ok(false);
    };
    Ok(!controls.is_empty()
        && controls.into_iter().all(|[u, v, _]| {
            let Some(u) = affine_parameter_interval(u, u_factor, u_offset) else {
                return false;
            };
            let Some(v) = affine_parameter_interval(v, v_factor, v_offset) else {
                return false;
            };
            parameter_interval_reaches_bounds(u, bounds[0], bounds[1])
                && parameter_interval_reaches_bounds(v, bounds[2], bounds[3])
        }))
}

fn linear_model_nurbs_points(
    nurbs: &NurbsCurve,
    range: [f64; 2],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<Point3>>, CodecError> {
    if (0..nurbs.pole_count()).any(|index| {
        nurbs
            .pole_rows()
            .weight_at(index)
            .is_some_and(|weight| weight != 1.0)
    }) {
        return Ok(None);
    }
    let Some(parameters) = linear_nurbs_parameters(
        nurbs.degree(),
        nurbs.knots(),
        nurbs.pole_count(),
        nurbs.periodic(),
        range,
    ) else {
        return Ok(None);
    };
    let mut points = Vec::new();
    for parameter in parameters {
        let Some(point) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, nurbs, parameter),
        )?)?
        else {
            return Ok(None);
        };
        points.push(point.get());
    }
    Ok(Some(points))
}

fn linear_pcurve_points(
    geometry: &PcurveGeometry,
    range: [f64; 2],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<[f64; 2]>>, CodecError> {
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return Ok(None);
    };
    if (0..nurbs.pole_rows().count()).any(|index| {
        nurbs
            .pole_rows()
            .weight_at(index)
            .is_some_and(|weight| weight != 1.0)
    }) {
        return Ok(None);
    }
    let Some(parameters) = linear_nurbs_parameters(
        nurbs.degree(),
        nurbs.knots(),
        nurbs.pole_rows().count(),
        nurbs.periodic(),
        range,
    ) else {
        return Ok(None);
    };
    let mut points = Vec::new();
    for parameter in parameters {
        let Some(point) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::pcurve_uv(ctx, geometry, parameter),
        )?)?
        else {
            return Ok(None);
        };
        points.push([point.u, point.v]);
    }
    Ok(Some(points))
}

fn append_path<T: Copy + PartialEq>(target: &mut Vec<T>, path: Vec<T>) -> bool {
    let Some(first) = path.first().copied() else {
        return false;
    };
    if target.last().is_some_and(|last| *last != first) {
        return false;
    }
    if target.is_empty() {
        target.extend(path);
    } else {
        target.extend(path.into_iter().skip(1));
    }
    true
}

fn normalize_model_ring_endpoints(points: &mut [Point3], tolerance: f64) {
    if let (Some(first), Some(last)) = (points.first().copied(), points.last_mut()) {
        if close(first, *last, tolerance) {
            *last = first;
        }
    }
}

fn normalize_parameter_ring_endpoints(points: &mut [[f64; 2]], tolerance: f64) {
    if let (Some(first), Some(last)) = (points.first().copied(), points.last_mut()) {
        let distance = (first[0] - last[0]).hypot(first[1] - last[1]);
        if distance.is_finite() && distance <= tolerance {
            *last = first;
        }
    }
}

fn linear_boundary_model_points(
    items: &[BoundaryItem],
    index: &ModelIndex<'_>,
    closure_tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<Point3>>, CodecError> {
    let mut points = Vec::new();
    for item in items {
        let Some(model_curve) = item.model_curve.as_ref() else {
            return Ok(None);
        };
        let Some(curve) = index.curves(model_curve.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            return Ok(None);
        };
        let mut curve_points = match curve.geometry.solved() {
            Some(SolvedCurveGeometry::Line(_)) => {
                let line = vec![item.start.get(), item.end.get()];
                line
            }
            Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
                let Some(range) = item.source_edge.param_range() else {
                    return Ok(None);
                };
                let Some(points) = linear_model_nurbs_points(nurbs, range.get(), ctx)? else {
                    return Ok(None);
                };
                points
            }
            _ => return Ok(None),
        };
        if curve_points.first().copied() != Some(item.start.get())
            || curve_points.last().copied() != Some(item.end.get())
        {
            return Ok(None);
        }
        if item.sense == Sense::Reversed {
            curve_points.reverse();
        }
        if !append_path(&mut points, curve_points) {
            return Ok(None);
        }
    }
    normalize_model_ring_endpoints(&mut points, closure_tolerance);
    Ok(Some(points))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BoundarySpace {
    Parameter,
    Model,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BoundarySurfaceKind {
    Bounded,
    Trimmed,
}

#[derive(Clone)]
enum LinearBoundaryGeometry {
    Parameter(Vec<[f64; 2]>),
    Model(Vec<[f64; 2]>),
}

fn linear_boundary_geometry(
    items: &[BoundaryItem],
    index: &ModelIndex<'_>,
    support: &SurfaceGeometry,
    resolution: f64,
    closure_tolerance: f64,
    surface_kind: BoundarySurfaceKind,
    ctx: &DecodeContext<'_>,
) -> Result<Option<LinearBoundaryGeometry>, CodecError> {
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) = support else {
        return Ok(None);
    };
    let origin = plane_surface.origin().get();
    let normal = plane_surface.frame().axis().as_raw();
    let Some(model_points) = linear_boundary_model_points(items, index, closure_tolerance, ctx)?
    else {
        return Ok(None);
    };
    let model_plane = (origin, *normal);
    for item in items {
        let Some(model_curve) = item.model_curve.as_ref() else {
            return Ok(None);
        };
        let Some(curve) = index.curves(model_curve.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            return Ok(None);
        };
        let Some(geometry) = curve.geometry.solved() else {
            return Ok(None);
        };
        if !super::geometry::curve_geometry_coplanar(
            geometry,
            index,
            cadmpeg_ir::transform::Transform::identity(),
            model_plane,
            resolution,
            &mut BTreeSet::new(),
            ctx,
        )? {
            return Ok(None);
        }
    }
    let Some(model_coordinates) = plane_coordinates(&model_points, model_plane) else {
        return Ok(None);
    };
    if surface_kind == BoundarySurfaceKind::Trimmed
        && items.iter().any(|item| item.parameter_curves_authoritative)
    {
        if !items.iter().all(|item| item.parameter_curves_authoritative) {
            return Ok(None);
        }
        let mut parameter_points = Vec::new();
        for item in items {
            if item.pcurves.is_empty() {
                return Ok(None);
            }
            let mut item_points = Vec::new();
            for (geometry, range) in &item.pcurves {
                let Some(points) = linear_pcurve_points(geometry, *range, ctx)? else {
                    return Ok(None);
                };
                if !append_path(&mut item_points, points) {
                    return Ok(None);
                }
            }
            if item.pcurves_run_backward() {
                item_points.reverse();
            }
            if !append_path(&mut parameter_points, item_points) {
                return Ok(None);
            }
        }
        normalize_parameter_ring_endpoints(&mut parameter_points, closure_tolerance);
        Ok(Some(LinearBoundaryGeometry::Parameter(parameter_points)))
    } else {
        Ok(Some(LinearBoundaryGeometry::Model(model_coordinates)))
    }
}

/// The stated interval of each parameter-curve use of each boundary item.
type UseRanges = Vec<Vec<Option<cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange>>>;

/// The use interval of each parameter curve of each item when the boundary
/// is traversed backward (`runs_backward`) or in source order: absent when
/// the collection runs in the coedge traversal, and the reversed interval of
/// the parameter curve when it runs against it. The error names why a
/// reversed interval cannot be stated.
fn use_ranges(items: &[BoundaryItem], runs_backward: bool) -> Result<UseRanges, &'static str> {
    items
        .iter()
        .map(|item| {
            let backward = item.pcurves_run_backward() != runs_backward;
            item.pcurves
                .iter()
                .map(|(_, [start, end])| {
                    if !backward {
                        return Ok(None);
                    }
                    cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::new([
                        *end, *start,
                    ])
                    .map(Some)
                    .map_err(|_| "a parameter curve has no interval whose reversal a use can state")
                })
                .collect()
        })
        .collect()
}

#[derive(Debug)]
struct SimpleRing(Vec<[f64; 2]>);

#[derive(Debug)]
struct NonSimpleRing;

impl SimpleRing {
    fn new(points: Vec<[f64; 2]>) -> Result<Self, NonSimpleRing> {
        if points.len() < 4 || points.first() != points.last() {
            return Err(NonSimpleRing);
        }
        for point in &points {
            if point.iter().any(|coordinate| !coordinate.is_finite()) {
                return Err(NonSimpleRing);
            }
        }
        for segment in points.windows(2) {
            if segment[0] == segment[1] {
                return Err(NonSimpleRing);
            }
        }
        if super::geometry::closed_polyline_has_duplicate(&points, |left, right| left == right) {
            return Err(NonSimpleRing);
        }
        if planar_polyline_has_self_intersection(&points) {
            return Err(NonSimpleRing);
        }
        Ok(Self(points))
    }

    fn first(&self) -> [f64; 2] {
        self.0[0]
    }

    fn interior(&self) -> &[[f64; 2]] {
        &self.0[..self.0.len() - 1]
    }

    fn points(&self) -> &[[f64; 2]] {
        &self.0
    }
}

fn planar_point_is_strictly_inside(point: [f64; 2], ring: &SimpleRing) -> bool {
    for segment in ring.points().windows(2) {
        if super::geometry::planar_segments_contain_point(point, [segment[0], segment[1]]) {
            return false;
        }
    }
    let mut inside = false;
    for segment in ring.points().windows(2) {
        let [left, right] = [segment[0], segment[1]];
        if (left[1] > point[1]) != (right[1] > point[1]) {
            let crossing =
                left[0] + (right[0] - left[0]) * (point[1] - left[1]) / (right[1] - left[1]);
            if point[0] < crossing {
                inside = !inside;
            }
        }
    }
    inside
}

/// The points that [`linear_boundary_rings`] validates in `space`: those of
/// the leading candidates that lie in it.
fn linear_boundary_ring_points(
    candidates: &[Option<LinearBoundaryGeometry>],
    space: BoundarySpace,
) -> usize {
    candidates
        .iter()
        .map_while(|candidate| match (space, candidate.as_ref()) {
            (BoundarySpace::Parameter, Some(LinearBoundaryGeometry::Parameter(points)))
            | (BoundarySpace::Model, Some(LinearBoundaryGeometry::Model(points))) => {
                Some(points.len())
            }
            _ => None,
        })
        .sum()
}

fn linear_boundary_rings(
    candidates: &[Option<LinearBoundaryGeometry>],
    space: BoundarySpace,
) -> Option<Result<Vec<SimpleRing>, NonSimpleRing>> {
    if candidates.is_empty() {
        return None;
    }
    let mut rings = Vec::new();
    for candidate in candidates {
        let ((BoundarySpace::Parameter, Some(LinearBoundaryGeometry::Parameter(points)))
        | (BoundarySpace::Model, Some(LinearBoundaryGeometry::Model(points)))) =
            (space, candidate.as_ref())
        else {
            return None;
        };
        let copied = points.clone();
        match SimpleRing::new(copied) {
            Ok(ring) => rings.push(ring),
            Err(error) => return Some(Err(error)),
        }
    }
    Some(Ok(rings))
}

fn rings_are_disjoint(rings: &[SimpleRing]) -> bool {
    for (left_index, left) in rings.iter().enumerate() {
        for right in rings.iter().skip(left_index + 1) {
            if planar_polylines_intersect(left.points(), right.points())
                || planar_point_is_strictly_inside(left.first(), right)
                || planar_point_is_strictly_inside(right.first(), left)
            {
                return false;
            }
        }
    }
    true
}

fn inner_boundaries_are_disjoint_and_inside(outer: &SimpleRing, inners: &[SimpleRing]) -> bool {
    for inner in inners {
        if planar_polylines_intersect(outer.points(), inner.points()) {
            return false;
        }
        for point in inner.interior() {
            if !planar_point_is_strictly_inside(*point, outer) {
                return false;
            }
        }
    }
    rings_are_disjoint(inners)
}

fn linear_boundary_relationship_is_valid(
    rings: Result<&[SimpleRing], &NonSimpleRing>,
    surface_kind: BoundarySurfaceKind,
    has_explicit_outer: bool,
    support: &SurfaceGeometry,
    support_bounds: Option<[Option<f64>; 4]>,
    periodic_parameters: [bool; 2],
) -> Option<bool> {
    let rings = match rings {
        Ok(rings) => rings,
        Err(NonSimpleRing) => return Some(false),
    };
    if surface_kind == BoundarySurfaceKind::Bounded {
        return Some(true);
    }
    if has_explicit_outer {
        let (outer, inners) = rings.split_first()?;
        return Some(inner_boundaries_are_disjoint_and_inside(outer, inners));
    }
    if periodic_parameters.iter().any(|periodic| *periodic) {
        return None;
    }
    match support_bounds {
        Some([Some(u_lower), Some(u_upper), Some(v_lower), Some(v_upper)])
            if u_lower.is_finite()
                && u_upper.is_finite()
                && v_lower.is_finite()
                && v_upper.is_finite()
                && u_lower < u_upper
                && v_lower < v_upper =>
        {
            for ring in rings {
                for point in ring.interior() {
                    if point[0] <= u_lower
                        || point[0] >= u_upper
                        || point[1] <= v_lower
                        || point[1] >= v_upper
                    {
                        return Some(false);
                    }
                }
            }
        }
        Some(_) => return None,
        None if !matches!(
            support,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
        ) =>
        {
            return None;
        }
        None => {}
    }
    Some(rings_are_disjoint(rings))
}

type HomogeneousPcurveSplit = (Vec<[f64; 4]>, Vec<[f64; 4]>);

/// Splits a Bézier polygon at `parameter` with de Casteljau's levels, keeping
/// only the level ends that the two halves use.
fn split_homogeneous_pcurve(
    controls: &[[f64; 4]],
    parameter: f64,
) -> Option<HomogeneousPcurveSplit> {
    if controls.is_empty() || !parameter.is_finite() || !(0.0..=1.0).contains(&parameter) {
        return None;
    }
    let mut level = controls.to_vec();
    let mut left = Vec::new();
    let mut right = Vec::new();
    left.push(*level.first()?);
    right.push(*level.last()?);
    while level.len() > 1 {
        for index in 0..level.len() - 1 {
            let (first, second) = (level[index], level[index + 1]);
            level[index] = std::array::from_fn(|axis| {
                (1.0 - parameter) * first[axis] + parameter * second[axis]
            });
        }
        level.pop();
        left.push(*level.first()?);
        right.push(*level.last()?);
    }
    right.reverse();
    Some((left, right))
}

#[cfg(test)]
fn pcurve_within_declared_bounds(
    geometry: &PcurveGeometry,
    range: [f64; 2],
    bounds: Option<[Option<f64>; 4]>,
    periodic: [bool; 2],
) -> bool {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &cadmpeg_core::decode::DecodePolicy::service())
            .expect("test setup");
    let bounds = bounds
        .map(|bounds| bounds.map(|bound| bound.map(|value| DeclaredInterval::around(value, 0.0))));
    pcurve_declared_interval_bounds(geometry, range, bounds, periodic, &ctx).expect("test setup")
        == PcurveBounds::Within
}

/// Whether a boundary pcurve stays inside the declared support intervals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PcurveBounds {
    Within,
    Outside,
    /// Restricting its Bézier spans would exceed [`MAX_BEZIER_BLENDS`].
    Unchecked,
}

/// A boundary pcurve resolved on its support, or the text of the
/// non-resource refusal.
type SharedPcurveGeometry = Result<Option<Vec<((PcurveGeometry, [f64; 2]), CurveId)>>, String>;

/// Boundary pcurve results keyed by (pcurve curve ID, support surface
/// sequence).
///
/// Both results depend only on the key, so a pcurve that many boundaries
/// share is resolved and checked against the support parameter bounds once,
/// and its [`MAX_BEZIER_BLENDS`] work is not repeated per reference.
#[derive(Default)]
struct SharedPcurves {
    geometry: BTreeMap<(CurveId, u32), SharedPcurveGeometry>,
    /// The support-bounds verdict after the source control-polygon fallback.
    bounds: BTreeMap<(CurveId, u32), PcurveBounds>,
}

#[cfg(test)]
thread_local! {
    /// Calls of [`pcurve_declared_interval_bounds`] on this thread.
    static SUPPORT_BOUNDS_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn pcurve_declared_interval_bounds(
    geometry: &PcurveGeometry,
    range: [f64; 2],
    bounds: Option<[Option<DeclaredInterval>; 4]>,
    periodic: [bool; 2],
    ctx: &DecodeContext<'_>,
) -> Result<PcurveBounds, CodecError> {
    #[cfg(test)]
    SUPPORT_BOUNDS_CHECKS.with(|checks| checks.set(checks.get() + 1));
    let Some(bounds) = bounds else {
        return Ok(PcurveBounds::Within);
    };
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return Ok(PcurveBounds::Outside);
    };
    let Some(degree) = usize::try_from(nurbs.degree()).ok() else {
        return Ok(PcurveBounds::Outside);
    };
    if !range[0].is_finite() || !range[1].is_finite() || range[0] >= range[1] {
        return Ok(PcurveBounds::Outside);
    }
    let knots = nurbs.knots();
    let span_count = knots
        .get(degree)
        .zip(knots.get(nurbs.pole_rows().count()))
        .map_or(1, |(start, end)| bezier_span_count(knots, [*start, *end]));
    if bezier_blends(span_count, degree).is_none_or(|blends| blends > MAX_BEZIER_BLENDS) {
        return Ok(PcurveBounds::Unchecked);
    }
    let Some(controls) = homogeneous_pcurve_controls(nurbs) else {
        return Ok(PcurveBounds::Outside);
    };
    let within =
        pcurve_spans_within_intervals(degree, knots, &controls, range, bounds, periodic, ctx)?;
    Ok(if within {
        PcurveBounds::Within
    } else {
        PcurveBounds::Outside
    })
}

/// The homogeneous controls `[w, w·u, w·v, 0]` of `nurbs`, or `None` where
/// a pole has no point or a weight is not positive.
fn homogeneous_pcurve_controls(nurbs: &PcurveNurbs) -> Option<Vec<[f64; 4]>> {
    let mut controls = Vec::new();
    for index in 0..nurbs.pole_rows().count() {
        let point = nurbs
            .pole_rows()
            .point_at(index)
            .map(cadmpeg_ir::units::FinitePoint2::get)?;
        let weight = nurbs.pole_rows().weight_at(index).unwrap_or(1.0);
        if weight <= 0.0 {
            return None;
        }
        controls.push([weight, weight * point.u, weight * point.v, 0.0]);
    }
    Some(controls)
}

/// The Bézier net of each knot span of a homogeneous parameter curve inside
/// `range`, in parameter order, or `None` where the curve has no valid net
/// or an end of `range` lies outside its domain. An empty or reversed
/// `range` holds no span and gives an empty list. Each end of `range` and
/// each knot between them with fewer than `degree` copies is first inserted
/// up to `degree` copies, so every span inside `range` starts and ends on at
/// least `degree` equal knots, also where the stored knots are unclamped.
fn restricted_pcurve_spans(
    degree: usize,
    knots: &[f64],
    controls: &[[f64; 4]],
    range: [f64; 2],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<Vec<[f64; 4]>>>, CodecError> {
    let Some(expected_knots) = controls
        .len()
        .checked_add(degree)
        .and_then(|value| value.checked_add(1))
    else {
        return Ok(None);
    };
    if degree == 0
        || degree >= controls.len()
        || knots.len() != expected_knots
        || knots.iter().any(|knot| !knot.is_finite())
        || knots.windows(2).any(|pair| pair[0] > pair[1])
    {
        return Ok(None);
    }
    let domain = [knots[degree], knots[controls.len()]];
    if !(domain[0] < domain[1]
        && range
            .iter()
            .all(|end| domain[0] <= *end && *end <= domain[1]))
    {
        return Ok(None);
    }
    if range[0] >= range[1] {
        return Ok(Some(Vec::new()));
    }
    let mut breaks = vec![range[0]];
    for &knot in knots {
        if range[0] < knot && knot < range[1] && breaks.last() != Some(&knot) {
            breaks.push(knot);
        }
    }
    breaks.push(range[1]);
    let multiplicity = |knot: f64| {
        knots.partition_point(|candidate| *candidate <= knot)
            - knots.partition_point(|candidate| *candidate < knot)
    };
    let mut insertions = 0_usize;
    for &value in &breaks {
        let Some(shortfall) = degree.checked_sub(multiplicity(value)) else {
            continue;
        };
        let Some(total) = insertions.checked_add(shortfall) else {
            return Ok(None);
        };
        insertions = total;
    }
    let mut net = RefiningNet::new(ctx, knots, controls, insertions)?;
    for value in breaks {
        for _ in multiplicity(value)..degree {
            if net.insert(value, degree, BlendCheck::Denominator).is_none() {
                return Ok(None);
            }
        }
    }
    let (refined_knots, refined_controls) = net.into_parts();
    let mut nets = Vec::new();
    for (span, pair) in refined_knots
        .windows(2)
        .enumerate()
        .take(refined_controls.len())
        .skip(degree)
    {
        if !(range[0] <= pair[0] && pair[0] < pair[1] && pair[1] <= range[1]) {
            continue;
        }
        let Some(span_controls) = span
            .checked_sub(degree)
            .and_then(|start| refined_controls.get(start..=span))
        else {
            return Ok(None);
        };
        nets.push(span_controls.to_vec());
    }
    Ok(Some(nets))
}

fn pcurve_spans_within_intervals(
    degree: usize,
    knots: &[f64],
    controls: &[[f64; 4]],
    range: [f64; 2],
    bounds: [Option<DeclaredInterval>; 4],
    periodic: [bool; 2],
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let in_bound =
        |value: f64, lower: Option<DeclaredInterval>, upper: Option<DeclaredInterval>| {
            value.is_finite()
                && lower.is_none_or(|lower| lower.is_finite() && value >= lower.lower_bound())
                && upper.is_none_or(|upper| upper.is_finite() && value <= upper.upper_bound())
        };
    let expand_periodic = |lower: Option<DeclaredInterval>,
                           upper: Option<DeclaredInterval>,
                           periodic: bool| match (lower, upper, periodic)
    {
        (Some(lower), Some(upper), true) => {
            let lower = DeclaredInterval::around(lower.lower_bound(), 0.0);
            let upper = DeclaredInterval::around(upper.upper_bound(), 0.0);
            let period = upper.subtract(lower);
            (period.is_finite() && period.is_strictly_positive())
                .then_some((Some(lower.subtract(period)), Some(upper.add(period))))
        }
        _ => Some((lower, upper)),
    };
    let Some((u_lower, u_upper)) = expand_periodic(bounds[0], bounds[1], periodic[0]) else {
        return Ok(false);
    };
    let Some((v_lower, v_upper)) = expand_periodic(bounds[2], bounds[3], periodic[1]) else {
        return Ok(false);
    };
    let Some(nets) = restricted_pcurve_spans(degree, knots, controls, range, ctx)? else {
        return Ok(false);
    };
    Ok(!nets.is_empty()
        && nets.iter().flatten().all(|control| {
            let weight = control[0];
            weight.is_finite()
                && weight > 0.0
                && in_bound(control[1] / weight, u_lower, u_upper)
                && in_bound(control[2] / weight, v_lower, v_upper)
        }))
}

fn periodic_surface_parameters(surface: &SurfaceGeometry) -> [bool; 2] {
    match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) => {
            [surface.u_periodic(), surface.v_periodic()]
        }
        _ => [false, false],
    }
}

fn surface_parameter_bounds(
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
    ctx: &DecodeContext<'_>,
) -> Result<Option<[Option<f64>; 4]>, CodecError> {
    fn visit(
        index: &ModelIndex<'_>,
        surface_id: &SurfaceId,
        visiting: &mut BTreeSet<SurfaceId>,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<[Option<f64>; 4]>, CodecError> {
        let _nested = ctx.enter_nested("iges support-bound surface chain")?;
        if visiting.contains(surface_id) {
            return Ok(None);
        }
        let visited_id = surface_id.clone();
        visiting.insert(visited_id);
        let Some(procedural) = index
            .procedural_surface_for_surface(surface_id.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            return Ok(None);
        };
        let bounds = match procedural.definition() {
            ProceduralSurfaceDefinition::Ruled { .. } => procedural
                .record_bounds()
                .map(RecordBounds::get)
                .map(|bounds| [bounds[0], bounds[1], Some(0.0), Some(1.0)]),
            ProceduralSurfaceDefinition::Extrusion(_) => procedural
                .record_bounds()
                .map(RecordBounds::get)
                .map(|bounds| [bounds[0], bounds[1], Some(0.0), Some(1.0)]),
            ProceduralSurfaceDefinition::Revolution(definition_payload) => {
                let angular_interval = definition_payload.angular_interval().endpoints();
                let transposed = *definition_payload.transposed();
                procedural
                    .record_bounds()
                    .map(RecordBounds::get)
                    .map(|bounds| {
                        if transposed {
                            [
                                Some(angular_interval[0]),
                                Some(angular_interval[1]),
                                bounds[0],
                                bounds[1],
                            ]
                        } else {
                            [
                                bounds[0],
                                bounds[1],
                                Some(angular_interval[0]),
                                Some(angular_interval[1]),
                            ]
                        }
                    })
            }
            _ => procedural.record_bounds().map(RecordBounds::get),
        };
        if let Some(bounds) = bounds {
            return Ok(Some(bounds));
        }
        let support = match procedural.definition() {
            ProceduralSurfaceDefinition::Offset(definition_payload) => {
                let support = definition_payload.support();
                support
            }
            ProceduralSurfaceDefinition::ParallelOffset(definition_payload) => {
                let support = definition_payload.support();
                support
            }
            ProceduralSurfaceDefinition::Replica { source, .. } => source,
            _ => return Ok(None),
        };
        visit(index, support, visiting, ctx)
    }

    visit(index, surface_id, &mut BTreeSet::new(), ctx)
}

fn pcurves_agree(
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
    pcurves: &[(PcurveGeometry, [f64; 2])],
    expected_start: Point3,
    expected_end: Point3,
    tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let mut mapped = Vec::new();
    for (geometry, range) in pcurves {
        let Some(start_uv) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::pcurve_uv(ctx, geometry, range[0]),
        )?)?
        else {
            return Ok(false);
        };
        let Some(start) = finite_or_refusal(cadmpeg_ir::eval::model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
            index,
            surface_id,
            start_uv.u,
            start_uv.v,
        ))?
        else {
            return Ok(false);
        };
        let Some(end_uv) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::pcurve_uv(ctx, geometry, range[1]),
        )?)?
        else {
            return Ok(false);
        };
        let Some(end) = finite_or_refusal(cadmpeg_ir::eval::model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
            index,
            surface_id,
            end_uv.u,
            end_uv.v,
        ))?
        else {
            return Ok(false);
        };
        mapped.push((start.get(), end.get()));
    }
    Ok(mapped
        .first()
        .is_some_and(|(start, _)| close(*start, expected_start, tolerance))
        && mapped
            .last()
            .is_some_and(|(_, end)| close(*end, expected_end, tolerance))
        && mapped
            .windows(2)
            .all(|pair| close(pair[0].1, pair[1].0, tolerance)))
}

fn edge_range_matches_curve(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    edge: &Edge,
    carrier_index: &ModelIndex<'_>,
    start: Point3,
    end: Point3,
    tolerance: f64,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let Some(curve_id) = edge.curve() else {
        return Ok(false);
    };
    let Some(curve) = carrier_index.curves(curve_id.as_str(), cadmpeg_ir::index::StandardIndex)
    else {
        return Ok(false);
    };
    let Some(range) = edge.param_range() else {
        return Ok(false);
    };
    if !range.iter().all(|parameter| parameter.is_finite()) {
        return Ok(false);
    }
    let geometry = &curve.geometry;
    let Some(evaluated_start) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
        cadmpeg_ir::eval::decode::curve_point(ctx, geometry, range[0]),
    )?)?
    else {
        return Ok(false);
    };
    let Some(evaluated_end) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
        cadmpeg_ir::eval::decode::curve_point(ctx, geometry, range[1]),
    )?)?
    else {
        return Ok(false);
    };
    Ok(
        close(evaluated_start.get(), start, tolerance)
            && close(evaluated_end.get(), end, tolerance),
    )
}

#[derive(Clone, Copy)]
struct BoundaryMatch<'a> {
    surface_id: &'a SurfaceId,
    pcurves: &'a [(PcurveGeometry, [f64; 2])],
    sense: Sense,
    tolerance: f64,
    parameter_curves_authoritative: bool,
}

fn select_boundary_edge(
    candidates: &[&Edge],
    carrier_index: &ModelIndex<'_>,
    boundary: BoundaryMatch<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<(Edge, FinitePoint3, FinitePoint3, PcurveDirection), BoundaryEdgeSelectionError> {
    let mut resolved = Vec::new();
    for &edge in candidates {
        let Some(start) = edge
            .start()
            .and_then(|vertex| point_position(carrier_index, vertex))
        else {
            continue;
        };
        let Some(end) = edge
            .end()
            .and_then(|vertex| point_position(carrier_index, vertex))
        else {
            continue;
        };
        resolved.push((edge, start, end));
    }
    select_boundary_edge_from_resolved(resolved, carrier_index, boundary, ctx)
}

fn select_boundary_edge_from_resolved(
    resolved: Vec<(&Edge, FinitePoint3, FinitePoint3)>,
    carrier_index: &ModelIndex<'_>,
    boundary: BoundaryMatch<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<(Edge, FinitePoint3, FinitePoint3, PcurveDirection), BoundaryEdgeSelectionError> {
    let BoundaryMatch {
        surface_id,
        pcurves,
        sense,
        tolerance,
        parameter_curves_authoritative,
    } = boundary;
    let candidates_with_endpoints = resolved.len();
    let mut matched = Vec::new();
    for (edge, start, end) in resolved {
        if edge_range_matches_curve(ctx, edge, carrier_index, start.get(), end.get(), tolerance)
            .map_err(|limit| BoundaryEdgeSelectionError::Resource(limit.into()))?
        {
            matched.push((edge, start, end));
        }
    }
    let candidates = matched;
    if candidates.is_empty() {
        return Err(if candidates_with_endpoints == 0 {
            BoundaryEdgeSelectionError::MissingEndpoints
        } else {
            BoundaryEdgeSelectionError::InvalidRange
        });
    }
    if pcurves.is_empty() {
        return if candidates.len() == 1 {
            let (edge, start, end) = candidates[0];
            Ok((
                clone_boundary_edge(edge),
                start,
                end,
                PcurveDirection::Traversal,
            ))
        } else {
            Err(BoundaryEdgeSelectionError::Ambiguous)
        };
    }

    let agreeing_in = |direction: Sense| {
        let mut agreeing = Vec::new();
        for candidate @ (_, start, end) in &candidates {
            let (expected_start, expected_end) = if direction == Sense::Forward {
                (*start, *end)
            } else {
                (*end, *start)
            };
            if pcurves_agree(
                carrier_index,
                surface_id,
                pcurves,
                expected_start.get(),
                expected_end.get(),
                tolerance,
                ctx,
            )
            .map_err(BoundaryEdgeSelectionError::Resource)?
            {
                agreeing.push(*candidate);
            }
        }
        Ok(agreeing)
    };
    let mut agreeing = agreeing_in(sense)?;
    let mut direction = PcurveDirection::Traversal;
    if agreeing.is_empty() && sense == Sense::Reversed {
        agreeing = agreeing_in(Sense::Forward)?;
        direction = PcurveDirection::ModelCurve;
    }
    match agreeing.as_slice() {
        [(edge, start, end)] => Ok((clone_boundary_edge(edge), *start, *end, direction)),
        [] if !parameter_curves_authoritative && candidates.len() == 1 => {
            let (edge, start, end) = candidates[0];
            Ok((
                clone_boundary_edge(edge),
                start,
                end,
                PcurveDirection::Disagrees,
            ))
        }
        [] => {
            if parameter_curves_authoritative {
                Err(BoundaryEdgeSelectionError::PcurveDisagreement)
            } else {
                Err(BoundaryEdgeSelectionError::Ambiguous)
            }
        }
        _ => Err(BoundaryEdgeSelectionError::Ambiguous),
    }
}

pub(super) fn clone_boundary_edge(edge: &Edge) -> Edge {
    let carrier = match &edge.carrier {
        cadmpeg_ir::topology::EdgeCarrier::Free => cadmpeg_ir::topology::EdgeCarrier::Free,
        cadmpeg_ir::topology::EdgeCarrier::Endpoints(range) => {
            cadmpeg_ir::topology::EdgeCarrier::Endpoints(*range)
        }
        cadmpeg_ir::topology::EdgeCarrier::Curve(curve) => {
            cadmpeg_ir::topology::EdgeCarrier::Curve(curve.clone())
        }
        cadmpeg_ir::topology::EdgeCarrier::Bounded(curve, range) => {
            cadmpeg_ir::topology::EdgeCarrier::Bounded(curve.clone(), *range)
        }
    };
    Edge {
        id: edge.id.clone(),
        carrier,
        ends: edge.ends.clone(),
        tolerance: edge.tolerance,
    }
}

fn synthesize_bounded_edge_for_curve(
    carrier_index: &ModelIndex<'_>,
    curve_id: &CurveId,
    stem: &crate::ids::Stem,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(Edge, FinitePoint3, FinitePoint3)>, CodecError> {
    let Some(curve) = carrier_index.curves(curve_id.as_str(), cadmpeg_ir::index::StandardIndex)
    else {
        return Ok(None);
    };
    let domain = curve
        .parameter_range
        .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
        .or_else(|| match curve.geometry.solved() {
            Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
                cadmpeg_ir::eval::nurbs_pcurve_parameter_domain(
                    nurbs.degree(),
                    nurbs.knots(),
                    nurbs.pole_count(),
                )
                .map(cadmpeg_ir::topology::IncreasingParameterInterval::endpoints)
            }
            _ => None,
        });
    let Some(range) = domain else {
        return Ok(None);
    };
    let Some(start) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
        cadmpeg_ir::eval::decode::curve_point(ctx, &curve.geometry, range[0]),
    )?)?
    else {
        return Ok(None);
    };
    let Some(end) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
        cadmpeg_ir::eval::decode::curve_point(ctx, &curve.geometry, range[1]),
    )?)?
    else {
        return Ok(None);
    };
    let Ok(carrier) = cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id.clone()), Some(range))
    else {
        return Ok(None);
    };
    Ok(Some((
        Edge {
            id: crate::ids::edge(stem),
            carrier,
            ends: None,
            tolerance: None,
        },
        start,
        end,
    )))
}

fn evaluate_pcurve_endpoints(
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
    pcurves: &[(PcurveGeometry, [f64; 2])],
    tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(FinitePoint3, FinitePoint3)>, CodecError> {
    let mut mapped = Vec::new();
    for (geometry, range) in pcurves {
        let Some(start_uv) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::pcurve_uv(ctx, geometry, range[0]),
        )?)?
        else {
            return Ok(None);
        };
        let Some(start) = finite_or_refusal(cadmpeg_ir::eval::model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
            index,
            surface_id,
            start_uv.u,
            start_uv.v,
        ))?
        else {
            return Ok(None);
        };
        let Some(end_uv) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::pcurve_uv(ctx, geometry, range[1]),
        )?)?
        else {
            return Ok(None);
        };
        let Some(end) = finite_or_refusal(cadmpeg_ir::eval::model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
            index,
            surface_id,
            end_uv.u,
            end_uv.v,
        ))?
        else {
            return Ok(None);
        };
        mapped.push((start, end));
    }
    let (Some(first), Some(last)) = (mapped.first(), mapped.last()) else {
        return Ok(None);
    };
    if !mapped
        .windows(2)
        .all(|pair| close(pair[0].1.get(), pair[1].0.get(), tolerance))
    {
        return Ok(None);
    }
    Ok(Some((first.0, last.1)))
}

fn expand_degraded_boundary_segments(
    segments: &[BoundarySegment],
    carrier_index: &ModelIndex<'_>,
    edges_by_curve: &BTreeMap<&CurveId, Vec<&Edge>>,
) -> Vec<ResolvedBoundarySegment> {
    let mut expanded = Vec::new();
    for segment in segments {
        let model_curve_id = segment
            .model_curve
            .map(|seq| crate::ids::curve(&crate::ids::Stem::directory(seq)));
        let pcurve_ids: Vec<CurveId> = segment
            .pcurves
            .iter()
            .map(|seq| crate::ids::curve(&crate::ids::Stem::directory(*seq)))
            .collect();
        if let Some(mc_id) = &model_curve_id {
            let has_bounded_edge = edges_by_curve
                .get(mc_id)
                .is_some_and(|edges| edges.iter().any(|edge| edge.param_range().is_some()));
            if !has_bounded_edge {
                if let Some(SolvedCurveGeometry::Composite {
                    segments: mc_children,
                    ..
                }) = carrier_index
                    .curves(mc_id.as_str(), cadmpeg_ir::index::StandardIndex)
                    .and_then(|curve| curve.geometry.solved())
                {
                    if !mc_children.is_empty() && mc_children.iter().all(|c| c.same_sense) {
                        let pc_children = if pcurve_ids.len() == 1 {
                            match carrier_index
                                .curves(pcurve_ids[0].as_str(), cadmpeg_ir::index::StandardIndex)
                                .and_then(|curve| curve.geometry.solved())
                            {
                                Some(SolvedCurveGeometry::Composite {
                                    segments: pc_segs, ..
                                }) if pc_segs.len() == mc_children.len()
                                    && pc_segs.iter().all(|c| c.same_sense) =>
                                {
                                    Some(pc_segs)
                                }
                                _ => None,
                            }
                        } else {
                            None
                        };
                        if let Some(pc_segs) = pc_children {
                            let pairs: Vec<_> = mc_children
                                .iter()
                                .zip(pc_segs.iter())
                                .map(|(mc, pc)| (mc.curve.clone(), Some(pc.curve.clone())))
                                .collect();
                            let iter: Box<dyn Iterator<Item = &(CurveId, Option<CurveId>)>> =
                                if segment.sense == Sense::Reversed {
                                    Box::new(pairs.iter().rev())
                                } else {
                                    Box::new(pairs.iter())
                                };
                            for (mc, pc) in iter {
                                expanded.push(ResolvedBoundarySegment {
                                    model_curve: Some(mc.clone()),
                                    pcurves: pc.clone().into_iter().collect(),
                                    sense: segment.sense,
                                    parameter_curves_authoritative: segment
                                        .parameter_curves_authoritative,
                                });
                            }
                            continue;
                        }
                        if pcurve_ids.is_empty() || !segment.parameter_curves_authoritative {
                            let iter: Box<
                                dyn Iterator<Item = &cadmpeg_ir::geometry::CompositeCurveSegment>,
                            > = if segment.sense == Sense::Reversed {
                                Box::new(mc_children.iter().rev())
                            } else {
                                Box::new(mc_children.iter())
                            };
                            for mc in iter {
                                expanded.push(ResolvedBoundarySegment {
                                    model_curve: Some(mc.curve.clone()),
                                    pcurves: Vec::new(),
                                    sense: segment.sense,
                                    parameter_curves_authoritative: false,
                                });
                            }
                            continue;
                        }
                    }
                }
            }
        }
        expanded.push(ResolvedBoundarySegment {
            model_curve: model_curve_id,
            pcurves: pcurve_ids,
            sense: segment.sense,
            parameter_curves_authoritative: segment.parameter_curves_authoritative,
        });
    }
    expanded
}

const TRIMMED_PARALLEL_THRESHOLD: usize = 32;
const TRIMMED_CHUNK: usize = 16;

struct TrimmingReadContext<'a, 'idx, 'entry> {
    ir: &'a CadIr,
    entries: &'idx BTreeMap<u32, &'entry DirectoryEntry>,
    records: &'idx BTreeMap<u32, &'entry ParameterRecord>,
    global: &'idx ProjectedGlobal,
    limits: super::geometry::ProjectionLimits,
    carrier_index: &'idx ModelIndex<'a>,
    edges_by_curve: &'idx BTreeMap<&'a CurveId, Vec<&'a Edge>>,
    boundaries: &'idx BTreeMap<u32, BoundaryDefinition>,
    owner_definition_by_entity: &'idx BTreeMap<u32, u32>,
    composite_index: &'idx std::sync::OnceLock<CompositeIndex>,
}

#[derive(Clone, Copy)]
enum PlanarBudgetCheck<'a> {
    Live(&'a super::geometry::PlanarPairBudget),
    Snapshot(usize),
}

struct TrimmedEntryOutcome<'entry> {
    losses: Vec<LossNote>,
    recorded_points: Vec<(PointId, crate::ids::Stem)>,
    recorded_surface: Option<(SurfaceId, u32)>,
    ring_points_to_admit: Option<usize>,
    staged: Option<sewing::StagedTrimmedFace<'entry>>,
}

fn stage_trimmed_entry<'entry>(
    entry: &'entry DirectoryEntry,
    shared_ctx: &TrimmingReadContext<'_, '_, 'entry>,
    shared_pcurves: &mut SharedPcurves,
    planar_budget: PlanarBudgetCheck<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<TrimmedEntryOutcome<'entry>, CodecError> {
    let mut losses = Vec::new();
    let mut recorded_points = Vec::new();
    let mut recorded_surface = None;
    let ir = shared_ctx.ir;
    let entries = shared_ctx.entries;
    let records = shared_ctx.records;
    let global = shared_ctx.global;
    let limits = shared_ctx.limits;
    let carrier_index = shared_ctx.carrier_index;
    let edges_by_curve = shared_ctx.edges_by_curve;
    let boundaries = shared_ctx.boundaries;
    let owner_definition_by_entity = shared_ctx.owner_definition_by_entity;

    let factor = global.length_factor_mm();
    let carrier_agreement_tolerance = global.minimum_resolution_mm();
    let Some(record) = records.get(&entry.sequence).copied() else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Unreadable,
            format_args!("Parameter Data record is missing"),
        );
        return Ok(TrimmedEntryOutcome {
            losses,
            recorded_points,
            recorded_surface,
            ring_points_to_admit: None,
            staged: None,
        });
    };
    let surface_kind = if entry.entity_type == 144 {
        BoundarySurfaceKind::Trimmed
    } else {
        BoundarySurfaceKind::Bounded
    };
    let (
        surface_sequence,
        boundary_sequences,
        has_explicit_outer,
        explicit_outer_sequence,
        mut valid,
    ) = if surface_kind == BoundarySurfaceKind::Trimmed {
        let Some(surface) = pointer(record, 1) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("trimmed-surface support pointer is invalid"),
            );
            return Ok(TrimmedEntryOutcome {
                losses,
                recorded_points,
                recorded_surface,
                ring_points_to_admit: None,
                staged: None,
            });
        };
        let Some(has_explicit_outer) = record.integer(2).and_then(|value| match value {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("trimmed-surface outer-boundary flag is not 0 or 1"),
            );
            return Ok(TrimmedEntryOutcome {
                losses,
                recorded_points,
                recorded_surface,
                ring_points_to_admit: None,
                staged: None,
            });
        };
        let Some(inner_count) = record.count(3) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("trimmed-surface inner-boundary count is invalid"),
            );
            return Ok(TrimmedEntryOutcome {
                losses,
                recorded_points,
                recorded_surface,
                ring_points_to_admit: None,
                staged: None,
            });
        };
        let mut sequences = Vec::new();
        // The outer boundary is stated in its own PTO field, so it travels
        // as its own value and is never recovered from a list position.
        let mut explicit_outer_sequence = None;
        if has_explicit_outer {
            let Some(outer) = pointer(record, 4) else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("trimmed-surface outer-boundary pointer is invalid"),
                );
                return Ok(TrimmedEntryOutcome {
                    losses,
                    recorded_points,
                    recorded_surface,
                    ring_points_to_admit: None,
                    staged: None,
                });
            };
            if entries
                .get(&outer)
                .is_none_or(|target| target.entity_type != 142 || target.form != 0)
            {
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    (!entries.contains_key(&outer)).then_some(outer),
                    Cause::Unreadable,
                    format_args!(
                        "trimmed-surface outer-boundary pointer does not target a Type 142 \
                     Form 0 entity"
                    ),
                );
                return Ok(TrimmedEntryOutcome {
                    losses,
                    recorded_points,
                    recorded_surface,
                    ring_points_to_admit: None,
                    staged: None,
                });
            }
            sequences.push(outer);
            explicit_outer_sequence = Some(outer);
        } else if !matches!(
            record.value(4),
            None | Some(TokenValue::Omitted | TokenValue::Integer(0))
        ) {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!(
                    "trimmed-surface parameter-domain outer-boundary pointer is neither zero \
                 nor omitted"
                ),
            );
            return Ok(TrimmedEntryOutcome {
                losses,
                recorded_points,
                recorded_surface,
                ring_points_to_admit: None,
                staged: None,
            });
        }
        let mut valid = true;
        for index in 0..inner_count {
            let Some(sequence) = pointer(record, 5 + index) else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("trimmed-surface inner-boundary pointer is invalid"),
                );
                valid = false;
                break;
            };
            if entries
                .get(&sequence)
                .is_none_or(|target| target.entity_type != 142 || target.form != 0)
            {
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    (!entries.contains_key(&sequence)).then_some(sequence),
                    Cause::Unreadable,
                    format_args!(
                        "trimmed-surface inner-boundary pointer does not target a Type 142 \
                     Form 0 entity"
                    ),
                );
                valid = false;
                break;
            }
            sequences.push(sequence);
        }
        (
            surface,
            sequences,
            has_explicit_outer,
            explicit_outer_sequence,
            valid,
        )
    } else {
        let Some(representation) = record.integer(1).filter(|value| matches!(value, 0 | 1)) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("bounded-surface representation type is not 0 or 1"),
            );
            return Ok(TrimmedEntryOutcome {
                losses,
                recorded_points,
                recorded_surface,
                ring_points_to_admit: None,
                staged: None,
            });
        };
        let Some(surface) = pointer(record, 2) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("bounded-surface support pointer is invalid"),
            );
            return Ok(TrimmedEntryOutcome {
                losses,
                recorded_points,
                recorded_surface,
                ring_points_to_admit: None,
                staged: None,
            });
        };
        let Some(count) = record.count(3).filter(|count| *count > 0) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("bounded-surface boundary count is not positive"),
            );
            return Ok(TrimmedEntryOutcome {
                losses,
                recorded_points,
                recorded_surface,
                ring_points_to_admit: None,
                staged: None,
            });
        };
        let mut sequences = Vec::new();
        let mut valid = true;
        for index in 0..count {
            let Some(sequence) = pointer(record, 4 + index) else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("bounded-surface boundary pointer is invalid"),
                );
                valid = false;
                break;
            };
            if entries
                .get(&sequence)
                .is_none_or(|target| target.entity_type != 141 || target.form != 0)
            {
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    (!entries.contains_key(&sequence)).then_some(sequence),
                    Cause::Unreadable,
                    format_args!(
                        "bounded-surface boundary pointer does not target a Type 141 Form 0 \
                     entity"
                    ),
                );
                valid = false;
                break;
            }
            if boundaries.get(&sequence).is_some_and(|boundary| {
                (representation == 0
                    && boundary
                        .segments
                        .iter()
                        .all(|segment| segment.pcurves.is_empty()))
                    || (representation == 1
                        && boundary
                            .segments
                            .iter()
                            .all(|segment| !segment.pcurves.is_empty()))
            }) {
                sequences.push(sequence);
            } else {
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    (!boundaries.contains_key(&sequence)).then_some(sequence),
                    Cause::Unreadable,
                    format_args!("bounded-surface representation disagrees with its boundary"),
                );
                valid = false;
                break;
            }
        }
        (surface, sequences, false, None, valid)
    };
    if !valid {
        return Ok(TrimmedEntryOutcome {
            losses,
            recorded_points,
            recorded_surface,
            ring_points_to_admit: None,
            staged: None,
        });
    }
    let surface_id = crate::ids::surface(&crate::ids::Stem::directory(surface_sequence));
    let Some(support_geometry) = carrier_index
        .surfaces(surface_id.as_str(), cadmpeg_ir::index::StandardIndex)
        .map(|surface| match &surface.geometry {
            SurfaceGeometry::Solved(solved) => {
                Ok::<_, CodecError>(SurfaceGeometry::Solved(solved.clone()))
            }
            SurfaceGeometry::Procedural {
                cache: Some(solved),
                ..
            } => Ok::<_, CodecError>(SurfaceGeometry::Solved(solved.clone())),
            SurfaceGeometry::Procedural {
                construction,
                cache: None,
            } => Ok(SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            }),
        })
        .transpose()?
    else {
        super::push_geometry_loss_needing(
            &mut losses,
            entry,
            Some(surface_sequence),
            Cause::Undecoded,
            format_args!("trimmed-surface support carrier is missing"),
        );
        return Ok(TrimmedEntryOutcome {
            losses,
            recorded_points,
            recorded_surface,
            ring_points_to_admit: None,
            staged: None,
        });
    };
    let mut candidate = ModelDraft::new();
    let stem = crate::ids::Stem::directory(entry.sequence);
    let body_id = crate::ids::body(&stem);
    let region_id = crate::ids::region(&stem);
    let shell_id = crate::ids::shell(&stem);
    let face_id = crate::ids::face(&stem);
    let mut candidate_boundary_vertex_derivations = Vec::new();
    let mut face_dependencies = Vec::new();
    let support_parameter_bounds = surface_parameter_bounds(carrier_index, &surface_id, ctx)?;
    let support_parameter_intervals = surface_parameter_bound_intervals(
        support_parameter_bounds,
        &surface_id,
        entries,
        records,
        global.real_precision(),
    );
    let periodic_parameters = periodic_surface_parameters(&support_geometry);
    let implicit_outer_domain = surface_kind == BoundarySurfaceKind::Trimmed
        && !has_explicit_outer
        && !boundary_sequences.is_empty();
    let mut implicit_boundary_curves = Vec::new();
    let mut implicit_boundary_pcurves = Vec::new();
    let mut loop_ids = Vec::new();
    let mut explicit_outer_loop: Option<cadmpeg_ir::ids::LoopId> = None;
    let mut linear_boundary_candidates = Vec::new();
    let mut face_tolerance = 0.0_f64;
    let mut drafts = Vec::new();
    for (boundary_index, sequence) in boundary_sequences.iter().copied().enumerate() {
        let Some(boundary) = boundaries.get(&sequence) else {
            super::push_geometry_loss_needing(
                &mut losses,
                entry,
                Some(sequence),
                Cause::Undecoded,
                format_args!("trimmed-surface boundary definition is missing"),
            );
            valid = false;
            break;
        };
        if boundary.surface != surface_sequence {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("boundary definition names a different support surface"),
            );
            valid = false;
            break;
        }
        let expanded_segments =
            expand_degraded_boundary_segments(&boundary.segments, carrier_index, edges_by_curve);
        for raw_seg in &boundary.segments {
            if let Some(mc) = raw_seg.model_curve {
                face_dependencies.push(mc);
            }
            face_dependencies.extend(raw_seg.pcurves.iter().copied());
        }
        let mut items = Vec::new();
        for (resolved_index, segment) in expanded_segments.into_iter().enumerate() {
            if let Some(mc_id) = &segment.model_curve {
                if let Some(seq) = native_sequence_from_id(mc_id.as_str(), "iges:model:curve#D") {
                    face_dependencies.push(seq);
                }
            }
            for pc_id in &segment.pcurves {
                if let Some(seq) = native_sequence_from_id(pc_id.as_str(), "iges:model:curve#D") {
                    face_dependencies.push(seq);
                }
            }
            let mut pcurves = Some(Vec::new());
            let mut pcurve_curve_ids = Vec::new();
            let mut pcurve_refusal = None;
            let mut missing_pcurve = None;
            for pcurve_id in &segment.pcurves {
                let resolved = match shared_pcurves
                    .geometry
                    .entry((pcurve_id.clone(), surface_sequence))
                {
                    Entry::Occupied(resolved) => resolved.get().clone(),
                    Entry::Vacant(slot) => {
                        let index = shared_ctx
                            .composite_index
                            .get_or_init(|| CompositeIndex::from_ir(ir));
                        let resolved = match (PcurveCollection {
                            index: carrier_index,
                            support: &PcurveSupport {
                                surface_id: &surface_id,
                                geometry: &support_geometry,
                                factor,
                            },
                            tolerance: Some(carrier_agreement_tolerance),
                            ctx,
                            composite_index: Some(index),
                            collected: BTreeMap::new(),
                        })
                        .collect(pcurve_id, 0)
                        {
                            Ok(resolved) => Ok(resolved),
                            Err(error) => Err(error.non_resource()?.to_string()),
                        };
                        slot.insert(resolved).clone()
                    }
                };
                match resolved {
                    Ok(Some(pieces)) => {
                        if let Some(pcurves) = pcurves.as_mut() {
                            for (geom_range, child_id) in pieces {
                                pcurves.push(geom_range);
                                pcurve_curve_ids.push(child_id);
                            }
                        }
                    }
                    Ok(None) => {
                        if carrier_index
                            .curves(pcurve_id.as_str(), cadmpeg_ir::index::StandardIndex)
                            .is_none()
                        {
                            missing_pcurve =
                                native_sequence_from_id(pcurve_id.as_str(), "iges:model:curve#D");
                        }
                        pcurves = None;
                        break;
                    }
                    Err(error) => {
                        pcurves = None;
                        pcurve_refusal = Some(error);
                        break;
                    }
                }
            }
            if let Some(error) = pcurve_refusal {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("boundary parameter curve states no NURBS carrier: {error}"),
                );
                valid = false;
                break;
            }
            let mut pcurves = match pcurves {
                Some(pcurves) => pcurves,
                None if segment.parameter_curves_authoritative => {
                    super::push_geometry_loss_needing(
                        &mut losses,
                        entry,
                        missing_pcurve,
                        Cause::Undecoded,
                        format_args!("boundary parameter curve has no NURBS carrier"),
                    );
                    valid = false;
                    break;
                }
                None => Vec::new(),
            };
            let mut pcurve_outside_support = false;
            let mut pcurve_unchecked = false;
            for ((geometry, range), pcurve_curve_id) in pcurves.iter().zip(&pcurve_curve_ids) {
                let bounds = match shared_pcurves
                    .bounds
                    .entry((pcurve_curve_id.clone(), surface_sequence))
                {
                    Entry::Occupied(bounds) => *bounds.get(),
                    Entry::Vacant(slot) => {
                        let bounds = pcurve_declared_interval_bounds(
                            geometry,
                            *range,
                            support_parameter_intervals,
                            periodic_parameters,
                            ctx,
                        )?;
                        let polygon_within = bounds != PcurveBounds::Within
                            && source_curve_control_polygon_within_bounds(
                                carrier_index,
                                pcurve_curve_id,
                                &PcurveSupport {
                                    surface_id: &surface_id,
                                    geometry: &support_geometry,
                                    factor,
                                },
                                support_parameter_intervals,
                                (entries, records),
                                global.real_precision(),
                                ctx,
                            )?;
                        *slot.insert(if polygon_within {
                            PcurveBounds::Within
                        } else {
                            bounds
                        })
                    }
                };
                if bounds != PcurveBounds::Within {
                    pcurve_unchecked = bounds == PcurveBounds::Unchecked;
                    pcurve_outside_support = !pcurve_unchecked;
                    break;
                }
            }
            if pcurve_unchecked {
                if segment.parameter_curves_authoritative {
                    super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("checking the boundary parameter curve against the support parameter bounds exceeds MAX_BEZIER_BLENDS"),
                );
                    valid = false;
                    break;
                }
                super::push_retained_geometry_loss(
                    &mut losses,
                    entry,
                    format_args!(
                        "checking the alternate boundary parameter curve against the support \
                     parameter bounds exceeds MAX_BEZIER_BLENDS; model-space curve retained"
                    ),
                );
                pcurves.clear();
            }
            if pcurve_outside_support {
                if segment.parameter_curves_authoritative {
                    super::push_given_up_loss(
                        &mut losses,
                        entry,
                        IgesLossCode::BoundaryPcurveOutsideSupportDomain,
                        Cause::Undecoded,
                        format_args!(
                            "IGES entity type {} form {}: boundary parameter curve leaves the \
                         declared support parameter bounds",
                            entry.entity_type, entry.form
                        ),
                    );
                    valid = false;
                    break;
                }
                super::push_attributed_loss(
                    &mut losses,
                    entry,
                    IgesLossCode::BoundaryPcurveOutsideSupportDomain,
                    format_args!(
                        concat!(
                        "IGES entity type {} form {}: alternate boundary parameter curve ",
                        "leaves the declared support parameter bounds; model-space curve retained",
                    ),
                        entry.entity_type, entry.form,
                    ),
                );
                pcurves.clear();
            }
            let (source_edge, start, end, pcurve_direction) = if let Some(model_curve_id) =
                &segment.model_curve
            {
                let synthesized_edge;
                let selected = if let Some(candidates) = edges_by_curve.get(model_curve_id) {
                    select_boundary_edge(
                        candidates,
                        carrier_index,
                        BoundaryMatch {
                            surface_id: &surface_id,
                            pcurves: &pcurves,
                            sense: segment.sense,
                            tolerance: carrier_agreement_tolerance,
                            parameter_curves_authoritative: segment.parameter_curves_authoritative,
                        },
                        ctx,
                    )
                } else if let Some((edge, start, end)) = synthesize_bounded_edge_for_curve(
                    carrier_index,
                    model_curve_id,
                    &stem.slot(boundary_index).slot(resolved_index),
                    ctx,
                )? {
                    synthesized_edge = edge;
                    select_boundary_edge_from_resolved(
                        vec![(&synthesized_edge, start, end)],
                        carrier_index,
                        BoundaryMatch {
                            surface_id: &surface_id,
                            pcurves: &pcurves,
                            sense: segment.sense,
                            tolerance: carrier_agreement_tolerance,
                            parameter_curves_authoritative: segment.parameter_curves_authoritative,
                        },
                        ctx,
                    )
                } else {
                    super::push_geometry_loss_needing(
                        &mut losses,
                        entry,
                        native_sequence_from_id(model_curve_id.as_str(), "iges:model:curve#D"),
                        Cause::Undecoded,
                        format_args!("boundary model curve has no bounded edge"),
                    );
                    valid = false;
                    break;
                };
                match selected {
                    Ok(selected) => selected,
                    Err(BoundaryEdgeSelectionError::MissingEndpoints) => {
                        super::push_geometry_loss(
                            &mut losses,
                            entry,
                            Cause::Undecoded,
                            format_args!("boundary model-curve endpoints are missing"),
                        );
                        valid = false;
                        break;
                    }
                    Err(BoundaryEdgeSelectionError::InvalidRange) => {
                        super::push_geometry_loss(
                            &mut losses,
                            entry,
                            Cause::Undecoded,
                            format_args!(
                                "boundary model-curve edge range does not evaluate to its vertices"
                            ),
                        );
                        valid = false;
                        break;
                    }
                    Err(BoundaryEdgeSelectionError::Ambiguous) => {
                        super::push_geometry_loss(
                            &mut losses,
                            entry,
                            Cause::Undecoded,
                            format_args!(
                                "boundary model curve maps to multiple ambiguous edge occurrences"
                            ),
                        );
                        valid = false;
                        break;
                    }
                    Err(BoundaryEdgeSelectionError::PcurveDisagreement) => {
                        super::push_geometry_loss(
                            &mut losses,
                            entry,
                            Cause::Undecoded,
                            format_args!(
                                "curve-on-surface carriers disagree beyond the minimum resolution"
                            ),
                        );
                        valid = false;
                        break;
                    }
                    Err(BoundaryEdgeSelectionError::Resource(error)) => {
                        return Err(error);
                    }
                }
            } else {
                let Some((start, end)) = evaluate_pcurve_endpoints(
                    carrier_index,
                    &surface_id,
                    &pcurves,
                    carrier_agreement_tolerance,
                    ctx,
                )?
                else {
                    super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!(
                        "boundary parameter curve endpoints could not be evaluated on support surface"
                    ),
                );
                    valid = false;
                    break;
                };
                (
                    Edge {
                        id: crate::ids::edge(&stem.slot(boundary_index).slot(resolved_index)),
                        carrier: cadmpeg_ir::topology::EdgeCarrier::Free,
                        ends: None,
                        tolerance: None,
                    },
                    start,
                    end,
                    PcurveDirection::Traversal,
                )
            };
            if pcurve_direction == PcurveDirection::Disagrees {
                super::push_attributed_loss(
                    &mut losses,
                    entry,
                    IgesLossCode::BoundaryPcurveDisagrees,
                    format_args!(
                        concat!(
                            "IGES entity type {} form {}: alternate boundary parameter curve ",
                            "does not compose its model-space curve; model-space curve retained",
                        ),
                        entry.entity_type, entry.form,
                    ),
                );
                pcurves.clear();
            }
            items.push(BoundaryItem {
                model_curve: segment.model_curve,
                sense: segment.sense,
                parameter_curves_authoritative: segment.parameter_curves_authoritative,
                source_edge,
                start,
                end,
                pcurves,
                pcurve_direction,
            });
        }
        if !valid {
            break;
        }
        if implicit_outer_domain {
            for item in &items {
                if let Some(model_curve) = &item.model_curve {
                    implicit_boundary_curves.push(model_curve.clone());
                }
            }
        }
        let traversal = |item: &BoundaryItem| {
            if item.sense == Sense::Forward {
                (item.start, item.end)
            } else {
                (item.end, item.start)
            }
        };
        let tolerance_policy = FaceTolerancePolicy::from_global(
            global,
            items
                .iter()
                .flat_map(|item| [item.start.get(), item.end.get()]),
        );
        let sewing_tolerance = tolerance_policy.topology_sewing;
        face_tolerance = face_tolerance.max(sewing_tolerance);
        if items.iter().enumerate().any(|(index, item)| {
            let (_, end) = traversal(item);
            let (next_start, _) = traversal(&items[(index + 1) % items.len()]);
            !close(end.get(), next_start.get(), sewing_tolerance)
        }) {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("ordered boundary segments do not form a closed ring"),
            );
            valid = false;
            break;
        }
        linear_boundary_candidates.push(linear_boundary_geometry(
            &items,
            carrier_index,
            &support_geometry,
            carrier_agreement_tolerance,
            sewing_tolerance,
            surface_kind,
            ctx,
        )?);
        drafts.push((boundary_index, sequence, items, sewing_tolerance));
    }
    if !valid {
        return Ok(TrimmedEntryOutcome {
            losses,
            recorded_points,
            recorded_surface,
            ring_points_to_admit: None,
            staged: None,
        });
    }
    let windings = if surface_kind == BoundarySurfaceKind::Trimmed {
        winding::trimmed_boundary_windings(
            drafts.iter().map(|(_, sequence, items, _)| {
                (items.as_slice(), explicit_outer_sequence == Some(*sequence))
            }),
            carrier_index,
            &support_geometry,
            support_parameter_bounds.map_or([None, None], |bounds| {
                [[0, 1], [2, 3]]
                    .map(|[low, high]| bounds[low].zip(bounds[high]).map(|(low, high)| [low, high]))
            }),
            global.minimum_resolution_mm(),
            ctx,
        )?
    } else {
        vec![winding::BoundaryWinding::Kept; drafts.len()]
    };
    for ((boundary_index, sequence, items, sewing_tolerance), winding) in
        drafts.into_iter().zip(windings)
    {
        let reversal = match winding {
            winding::BoundaryWinding::Kept => Ok(false),
            winding::BoundaryWinding::Reversed => use_ranges(&items, true).map(|_| true),
            winding::BoundaryWinding::Unresolved(reason) => Err(reason),
        };
        let runs_backward = reversal.unwrap_or_else(|reason| {
            super::push_attributed_loss(
                &mut losses,
                entry,
                IgesLossCode::BoundaryWindingUnresolved,
                format_args!(
                    "IGES Type 144 boundary {boundary_index} keeps its source traversal: {reason}"
                ),
            );
            false
        });
        let use_ranges = match use_ranges(&items, runs_backward) {
            Ok(use_ranges) => use_ranges,
            Err(reason) => {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("{reason}"),
                );
                valid = false;
                break;
            }
        };
        let loop_id = crate::ids::r#loop(&stem.slot(boundary_index));
        let mut coedge_ids = Vec::new();
        let mut source_endpoints = Vec::new();
        for (index, item) in items.iter().enumerate() {
            coedge_ids.push(crate::ids::coedge(&stem.slot(boundary_index).slot(index)));
            for (endpoint, position) in [
                (BoundaryEndpoint::Start, item.start),
                (BoundaryEndpoint::End, item.end),
            ] {
                source_endpoints.push(BoundaryVertexSourceEndpoint {
                    edge: item.source_edge.id.to_string(),
                    endpoint,
                    position,
                });
            }
        }
        let Some(checked_sewing_tolerance) =
            cadmpeg_ir::scalar::PositiveReal::new(sewing_tolerance)
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("boundary sewing tolerance is invalid"),
            );
            valid = false;
            break;
        };
        if source_endpoints.len() > limits.boundary_cluster_endpoints {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!(
                    "boundary has {} segment endpoints; endpoint clustering is limited to {}",
                    source_endpoints.len(),
                    limits.boundary_cluster_endpoints
                ),
            );
            valid = false;
            break;
        }
        let (vertex_ids, derivations) = match create_boundary_vertices_recording(
            &mut candidate,
            &stem,
            (
                &format!("iges:entity:directory#{}", entry.sequence),
                boundary_index,
            ),
            &source_endpoints,
            checked_sewing_tolerance,
            &mut recorded_points,
            ctx,
        ) {
            Ok(result) => result,
            Err(BoundaryVertexCreationError::Cluster(
                BoundaryVertexClusterError::NonTransitive,
            )) => {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("boundary endpoint tolerance neighborhoods are non-transitive"),
                );
                valid = false;
                break;
            }
            Err(BoundaryVertexCreationError::Resource(error)) => return Err(error),
        };

        candidate_boundary_vertex_derivations.extend(derivations);
        for (segment_index, item) in items.into_iter().enumerate() {
            let uses_run_backward = item.pcurves_run_backward() != runs_backward;
            let edge_id = crate::ids::edge(&stem.slot(boundary_index).slot(segment_index));
            let start_vertex = vertex_ids[segment_index * 2].clone();
            let end_vertex = vertex_ids[segment_index * 2 + 1].clone();
            let carrier = match cadmpeg_ir::topology::EdgeCarrier::new(
                item.model_curve,
                item.source_edge
                    .param_range()
                    .map(cadmpeg_ir::units::FiniteVector::get),
            ) {
                Ok(carrier) => carrier,
                Err(error) => {
                    super::push_geometry_loss(
                        &mut losses,
                        entry,
                        Cause::Undecoded,
                        format_args!("{error}"),
                    );
                    valid = false;
                    break;
                }
            };
            ctx.charge_entities(1, "iges_geometry_trimming")?;
            candidate.geometry_mut().edges.push(Edge {
                id: edge_id.clone(),
                carrier,
                ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                    start_vertex,
                    end_vertex,
                )),
                tolerance: Some(
                    cadmpeg_ir::scalar::PositiveLength::from_assigned_positive_real(
                        checked_sewing_tolerance,
                    ),
                ),
            });
            if item
                .pcurves
                .iter()
                .any(|(_, range)| cadmpeg_ir::units::FiniteVector::new(*range).is_none())
            {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("{}", PcurveMetadata::NON_FINITE_PARAMETER_RANGE),
                );
                valid = false;
                break;
            }
            let mut pcurve_uses = Vec::new();
            for (pcurve_index, ((geometry, parameter_range), use_range)) in item
                .pcurves
                .into_iter()
                .zip(use_ranges[segment_index].iter().copied())
                .enumerate()
            {
                let id = crate::ids::pcurve(
                    &stem
                        .slot(boundary_index)
                        .slot(segment_index)
                        .slot(pcurve_index),
                );
                if implicit_outer_domain {
                    implicit_boundary_pcurves.push(id.clone());
                }

                ctx.charge_entities(1, "iges_geometry_trimming")?;
                candidate.geometry_mut().pcurves.push(Pcurve {
                    id: id.clone(),
                    geometry,
                    metadata: PcurveMetadata::general(
                        None,
                        cadmpeg_ir::units::FiniteVector::new(parameter_range),
                        None,
                    ),
                });
                pcurve_uses.push(PcurveUse {
                    pcurve: id,
                    isoparametric: None,
                    parameter_range: use_range,
                });
            }
            if uses_run_backward {
                pcurve_uses.reverse();
            }
            let coedge_id = coedge_ids[segment_index].clone();
            ctx.charge_entities(1, "iges_geometry_trimming")?;
            candidate.geometry_mut().coedges.push(Coedge {
                id: coedge_id.clone(),
                owner_loop: loop_id.clone(),
                edge: edge_id,
                radial_next: coedge_id,
                sense: match (item.sense, runs_backward) {
                    (Sense::Forward, false) | (Sense::Reversed, true) => Sense::Forward,
                    (Sense::Forward, true) | (Sense::Reversed, false) => Sense::Reversed,
                },
                pcurves: pcurve_uses,
                use_curve: None,
            });
        }
        if runs_backward {
            coedge_ids.reverse();
        }
        let Ok(ring) = cadmpeg_ir::topology::LoopRing::new(coedge_ids, Vec::new()) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("boundary loop contains no coedges"),
            );
            valid = false;
            break;
        };
        ctx.charge_entities(1, "iges_geometry_trimming")?;
        candidate.geometry_mut().loops.push(Loop {
            id: loop_id.clone(),
            face: face_id.clone(),
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(ring),
        });
        if explicit_outer_sequence == Some(sequence) {
            explicit_outer_loop = Some(loop_id.clone());
        }

        loop_ids.push(loop_id);
    }
    if !valid {
        return Ok(TrimmedEntryOutcome {
            losses,
            recorded_points,
            recorded_surface,
            ring_points_to_admit: None,
            staged: None,
        });
    }
    // At most one space has a leading candidate, so this sum counts the
    // points of the one ring set `linear_boundary_rings` validates.
    let ring_points =
        linear_boundary_ring_points(&linear_boundary_candidates, BoundarySpace::Parameter)
            + linear_boundary_ring_points(&linear_boundary_candidates, BoundarySpace::Model);
    let admitted = match planar_budget {
        PlanarBudgetCheck::Live(budget) => budget.admit(ring_points),
        PlanarBudgetCheck::Snapshot(remaining) => ring_points
            .checked_mul(ring_points)
            .is_some_and(|pairs| pairs <= remaining),
    };
    if !admitted {
        super::push_geometry_loss(
        &mut losses,
        entry,
        Cause::Undecoded,
        format_args!(
            "validating {ring_points} linear boundary points does not fit the pass's remaining MAX_PLANAR_POINT_PAIRS allowance"
        ),
    );
        return Ok(TrimmedEntryOutcome {
            losses,
            recorded_points,
            recorded_surface,
            ring_points_to_admit: None,
            staged: None,
        });
    }
    let linear_rings =
        match linear_boundary_rings(&linear_boundary_candidates, BoundarySpace::Parameter) {
            Some(rings) => Some(rings),
            None => linear_boundary_rings(&linear_boundary_candidates, BoundarySpace::Model),
        };
    let linear_relationship = match linear_rings {
        Some(rings) => linear_boundary_relationship_is_valid(
            rings.as_deref(),
            surface_kind,
            has_explicit_outer,
            &support_geometry,
            support_parameter_bounds,
            periodic_parameters,
        ),
        None => None,
    };
    if linear_relationship == Some(false) {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Undecoded,
            format_args!(
                "{}",
                if surface_kind == BoundarySurfaceKind::Trimmed {
                    "trimmed-surface boundary loops are not simple, disjoint, and correctly nested"
                } else {
                    "boundary loop is not a simple closed carrier"
                }
            ),
        );
        return Ok(TrimmedEntryOutcome {
            losses,
            recorded_points,
            recorded_surface,
            ring_points_to_admit: Some(ring_points),
            staged: None,
        });
    }
    // A face with no loop lies on the support itself; read its stated
    // geometry, not the solved copy above, so a procedural support keeps
    // the domain its construction gives it.
    let face_support = if implicit_outer_domain || !loop_ids.is_empty() {
        None
    } else {
        carrier_index
            .surfaces(surface_id.as_str(), cadmpeg_ir::index::StandardIndex)
            .map(|surface| surface.geometry.clone())
    };
    let face_surface_id = if implicit_outer_domain {
        let derived_surface_id = crate::ids::surface(
            &crate::ids::Stem::directory(entry.sequence).part(crate::ids::Word::ImplicitOuter),
        );
        recorded_surface = Some((derived_surface_id.clone(), entry.sequence));
        ctx.charge_entities(1, "iges_geometry_trimming")?;
        candidate.geometry_mut().surfaces.push(Surface {
            id: derived_surface_id.clone(),
            geometry: support_geometry,
            source_object: Some(match source_object(entry) {
                Ok(source) => source,
                Err(error) => {
                    super::push_geometry_loss(
                        &mut losses,
                        entry,
                        Cause::Undecoded,
                        format_args!("{}", super::non_resource_error(error)?),
                    );
                    return Ok(TrimmedEntryOutcome {
                        losses,
                        recorded_points,
                        recorded_surface,
                        ring_points_to_admit: Some(ring_points),
                        staged: None,
                    });
                }
            }),
        });
        let record_bounds = match support_parameter_bounds
            .map(RecordBounds::try_new)
            .transpose()
        {
            Ok(record_bounds) => record_bounds,
            Err(error) => {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("{error}"),
                );
                return Ok(TrimmedEntryOutcome {
                    losses,
                    recorded_points,
                    recorded_surface,
                    ring_points_to_admit: Some(ring_points),
                    staged: None,
                });
            }
        };

        ctx.charge_entities(1, "iges_geometry_trimming")?;
        let _attached = candidate.geometry_mut().add_procedural_surface(
            &derived_surface_id.clone(),
            ProceduralSurface::new(
                crate::ids::procedural_surface(
                    &crate::ids::Stem::directory(entry.sequence)
                        .part(crate::ids::Word::ImplicitOuter),
                ),
                ProceduralSurfaceDefinition::CurveBounded {
                    support: surface_id.clone(),
                    boundaries: implicit_boundary_curves,
                    boundary_pcurves: implicit_boundary_pcurves,
                    implicit_outer: true,
                },
                record_bounds,
            ),
        );
        derived_surface_id
    } else {
        surface_id
    };
    let checked_face_tolerance = if face_tolerance > 0.0 {
        let Some(value) = cadmpeg_ir::scalar::PositiveLength::new(face_tolerance) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("face tolerance is invalid"),
            );
            return Ok(TrimmedEntryOutcome {
                losses,
                recorded_points,
                recorded_surface,
                ring_points_to_admit: Some(ring_points),
                staged: None,
            });
        };
        Some(value)
    } else {
        None
    };
    let face_loops = match explicit_outer_loop {
        Some(outer) => {
            let inner = loop_ids.into_iter().filter(|id| *id != outer).collect();
            cadmpeg_ir::topology::FaceLoops::classified(outer, inner)
        }
        None => {
            let (face_loops, unbounded) =
                cadmpeg_ir::topology::FaceLoops::unspecified_on(loop_ids, face_support.as_ref());
            if let Some(kind) = unbounded {
                super::push_attributed_loss(
                &mut losses,
                entry,
                IgesLossCode::TopologyFaceBoundaryUnstated,
                format_args!(
                    "IGES Type {} states no boundary on a {kind}, which no face covers whole: face {face_id} is stated partial",
                    entry.entity_type
                ),
            );
            }
            face_loops
        }
    };
    ctx.charge_entities(1, "iges_geometry_trimming")?;
    candidate.geometry_mut().faces.push(Face {
        id: face_id.clone(),
        shell: shell_id.clone(),
        surface: face_surface_id,
        sense: Sense::Forward,
        loops: face_loops,
        name: None,
        color: None,
        tolerance: checked_face_tolerance,
    });
    ctx.charge_entities(1, "iges_geometry_trimming")?;
    let shell = Shell::new(shell_id.clone(), region_id.clone());
    candidate.geometry_mut().shells.push(shell);
    let region_shells = vec![shell_id];
    ctx.charge_entities(1, "iges_geometry_trimming")?;
    candidate.geometry_mut().regions.push(Region::new(
        region_id.clone(),
        body_id.clone(),
        region_shells,
    ));
    ctx.charge_entities(1, "iges_geometry_trimming")?;
    candidate.geometry_mut().bodies.push(Body {
        id: body_id.clone(),
        kind: BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    candidate.model_mut().finalize();

    Ok(TrimmedEntryOutcome {
        losses,
        recorded_points,
        recorded_surface,
        ring_points_to_admit: Some(ring_points),
        staged: Some(sewing::StagedTrimmedFace {
            entry,
            draft: candidate,
            derivations: candidate_boundary_vertex_derivations,
            dependencies: face_dependencies,
            owner_group: owner_definition_by_entity.get(&entry.sequence).copied(),
            body_id,
            face_id,
        }),
    })
}

fn apply_trimmed_outcome<'entry>(
    outcome: TrimmedEntryOutcome<'entry>,
    losses: &mut Vec<LossNote>,
    sequences: &mut super::geometry::SourceSequences,
    staged: &mut Vec<sewing::StagedTrimmedFace<'entry>>,
) {
    losses.extend(outcome.losses);
    for (point_id, point_stem) in outcome.recorded_points {
        sequences.record_point(&point_id, &point_stem);
    }
    if let Some((surface_id, seq)) = outcome.recorded_surface {
        sequences.record_surface(&surface_id, seq);
    }
    if let Some(staged_face) = outcome.staged {
        staged.push(staged_face);
    }
}

pub(super) fn project(
    ir: &mut CadIr,
    directory: &[DirectoryEntry],
    parameters: &[ParameterRecord],
    global: &ProjectedGlobal,
    limits: super::geometry::ProjectionLimits,
    ctx: &DecodeContext<'_>,
    sequences: &mut super::geometry::SourceSequences,
) -> Result<(ProjectionOutcome, Vec<BoundaryVertexDerivation>), CodecError> {
    let records = crate::parameter::by_directory(parameters);
    let entries = crate::directory::by_sequence(directory);
    let mut decoded = BTreeSet::new();
    let mut losses = Vec::new();
    let mut boundary_vertex_derivations = Vec::new();
    let mut boundaries = BTreeMap::new();
    let planar_pairs = super::geometry::PlanarPairBudget::new(limits);

    let carrier_index = ModelIndex::new_model_only(ir);

    let composite_index = std::sync::OnceLock::new();
    let mut shared_pcurves = SharedPcurves::default();
    let mut edges_by_curve = BTreeMap::<&CurveId, Vec<&Edge>>::new();
    for edge in &ir.geometry.edges {
        if let Some(curve) = edge.curve() {
            edges_by_curve.entry(curve).or_default().push(edge);
        }
    }
    let mut owner_definition_by_entity = BTreeMap::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 308 && entry.form == 0)
    {
        let Some(record) = records.get(&entry.sequence).copied() else {
            continue;
        };
        let Some(count) = record.count(3) else {
            continue;
        };
        for offset in 0..count {
            if let Some(member) = pointer(record, 4 + offset) {
                owner_definition_by_entity
                    .entry(member)
                    .or_insert(entry.sequence);
            }
        }
    }
    let mut staged = Vec::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 142 && entry.form == 0)
    {
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let Some(preference) = record
            .integer(5)
            .filter(|value| matches!(value, 0..=3) && matches!(record.integer(1), Some(0..=3)))
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("curve-on-surface creation or preference flag is invalid"),
            );
            continue;
        };
        let Some(surface) = pointer(record, 2) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("curve-on-surface surface pointer is invalid"),
            );
            continue;
        };
        let pcurve = match record.integer(3) {
            Some(0) => None,
            Some(value) => u32::try_from(value)
                .ok()
                .filter(|sequence| sequence % 2 == 1),
            None => None,
        };
        if record
            .integer(3)
            .is_none_or(|value| value != 0 && pcurve.is_none())
        {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("curve-on-surface parameter curve pointer is invalid"),
            );
            continue;
        }
        let raw_model_curve = record.integer(4);
        let model_curve = match raw_model_curve {
            Some(0) => None,
            Some(value) => u32::try_from(value)
                .ok()
                .filter(|sequence| sequence % 2 == 1),
            None => None,
        };
        if raw_model_curve.is_none_or(|value| value != 0 && model_curve.is_none()) {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("curve-on-surface model curve pointer is invalid"),
            );
            continue;
        }
        if pcurve.is_none() && model_curve.is_none() {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("curve-on-surface states neither parameter curve nor model curve"),
            );
            continue;
        }
        if let Some(pcurve_sequence) = pcurve {
            let Some(pcurve_entry) = entries.get(&pcurve_sequence) else {
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    Some(pcurve_sequence),
                    Cause::Unreadable,
                    format_args!("parameter curve does not have entity-use flag 05"),
                );
                continue;
            };
            if pcurve_entry.status.use_flag(global.global_table()) != Some(UseFlag::Parametric) {
                losses.push(IgesLossCode::DirectoryMetadataNoncanonical.note(format!(
                    "Directory D{} Type 142 parameter curve D{} does not have entity-use flag 05; retained",
                    entry.sequence, pcurve_sequence,
                )));
            }
        }
        let mut pcurves = Vec::new();
        if let Some(pcurve) = pcurve {
            pcurves.push(pcurve);
        }
        let segments = vec![BoundarySegment {
            pcurves,
            model_curve,
            sense: Sense::Forward,
            parameter_curves_authoritative: pcurve.is_some()
                && (preference != 2 || model_curve.is_none()),
        }];
        boundaries.insert(entry.sequence, BoundaryDefinition { surface, segments });
        decoded.insert(entry.sequence);
    }
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 141 && entry.form == 0)
    {
        let Some(record) = records.get(&entry.sequence).copied() else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Parameter Data record is missing"),
            );
            continue;
        };
        let Some(boundary_type) = record.integer(1).filter(|value| matches!(value, 0 | 1)) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("boundary representation type is not 0 or 1"),
            );
            continue;
        };
        let Some(preference) = record.integer(2).filter(|value| matches!(value, 0..=3)) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("boundary preference flag is invalid"),
            );
            continue;
        };
        let Some(surface) = pointer(record, 3) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("boundary support pointer is invalid"),
            );
            continue;
        };
        let Some(segment_count) = record.count(4).filter(|count| *count > 0) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("boundary segment count is not positive"),
            );
            continue;
        };
        let mut index = 5;
        let mut segments = Vec::new();
        let mut valid = true;
        for _ in 0..segment_count {
            let Some(model_curve) = pointer(record, index) else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("boundary model-curve pointer is invalid"),
                );
                valid = false;
                break;
            };
            let sense = match record.integer(index + 1) {
                Some(1) => Sense::Forward,
                Some(2) => Sense::Reversed,
                _ => {
                    super::push_geometry_loss(
                        &mut losses,
                        entry,
                        Cause::Unreadable,
                        format_args!("boundary segment sense is not 1 or 2"),
                    );
                    valid = false;
                    break;
                }
            };
            let Some(pcurve_count) = record.count(index + 2) else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("boundary pcurve count is invalid"),
                );
                valid = false;
                break;
            };
            if (boundary_type == 0 && pcurve_count != 0)
                || (boundary_type == 1 && pcurve_count == 0)
            {
                super::push_geometry_loss(&mut losses, entry, Cause::Unreadable, format_args!("boundary pcurve collection cardinality disagrees with its representation type"));
                valid = false;
                break;
            }
            let mut pcurves = Vec::new();
            for pcurve_index in 0..pcurve_count {
                let Some(pcurve) = pointer(record, index + 3 + pcurve_index) else {
                    pcurves.clear();
                    break;
                };
                let Some(pcurve_entry) = entries.get(&pcurve) else {
                    super::push_geometry_loss_needing(
                        &mut losses,
                        entry,
                        Some(pcurve),
                        Cause::Unreadable,
                        format_args!("boundary pcurve does not have entity-use flag 05"),
                    );
                    pcurves.clear();
                    break;
                };
                if pcurve_entry.status.use_flag(global.global_table()) != Some(UseFlag::Parametric)
                {
                    losses.push(IgesLossCode::DirectoryMetadataNoncanonical.note(format!(
                        "Directory D{} Type 141 boundary pcurve D{} does not have entity-use flag 05; retained",
                        entry.sequence, pcurve,
                    )));
                }
                pcurves.push(pcurve);
            }
            if pcurves.len() != pcurve_count {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("boundary pcurve pointer is invalid"),
                );
                valid = false;
                break;
            }
            segments.push(BoundarySegment {
                model_curve: Some(model_curve),
                pcurves,
                sense,
                parameter_curves_authoritative: preference != 1,
            });
            index += 3 + pcurve_count;
        }
        if valid {
            boundaries.insert(entry.sequence, BoundaryDefinition { surface, segments });
            decoded.insert(entry.sequence);
        }
    }

    let trimmed_entries: Vec<&DirectoryEntry> = directory
        .iter()
        .filter(|entry| matches!(entry.entity_type, 143 | 144) && entry.form == 0)
        .collect();
    {
        let read_ctx = TrimmingReadContext {
            ir,
            entries: &entries,
            records: &records,
            global,
            limits,
            carrier_index: &carrier_index,
            edges_by_curve: &edges_by_curve,
            boundaries: &boundaries,
            owner_definition_by_entity: &owner_definition_by_entity,
            composite_index: &composite_index,
        };
        let schedule = cadmpeg_core::parallelism::Schedule::default();
        if trimmed_entries.len() < TRIMMED_PARALLEL_THRESHOLD || schedule.runs_serially() {
            for entry in trimmed_entries {
                let outcome = stage_trimmed_entry(
                    entry,
                    &read_ctx,
                    &mut shared_pcurves,
                    PlanarBudgetCheck::Live(&planar_pairs),
                    ctx,
                )?;
                apply_trimmed_outcome(outcome, &mut losses, sequences, &mut staged);
            }
        } else {
            let chunks: Vec<&[&DirectoryEntry]> = trimmed_entries.chunks(TRIMMED_CHUNK).collect();
            let snapshot = planar_pairs.remaining();
            let forks = ctx.fork_each(schedule.workers, &chunks, |fork_ctx, chunk| {
                let mut local_pcurves = SharedPcurves::default();
                Some(
                    chunk
                        .iter()
                        .map(|entry| {
                            stage_trimmed_entry(
                                entry,
                                &read_ctx,
                                &mut local_pcurves,
                                PlanarBudgetCheck::Snapshot(snapshot),
                                fork_ctx,
                            )
                        })
                        .collect::<Result<Vec<_>, CodecError>>(),
                )
            });
            let mut committed_chunks = 0_usize;
            for forked in forks {
                let Ok(ref items) = forked.value else {
                    break;
                };
                let mut remaining = planar_pairs.remaining();
                let mut fits = true;
                for item in items {
                    if let Some(points) = item.ring_points_to_admit {
                        match points.checked_mul(points) {
                            Some(pairs) if pairs <= remaining => remaining -= pairs,
                            _ => {
                                fits = false;
                                break;
                            }
                        }
                    }
                }
                if !fits || !ctx.commit_fork(&forked) {
                    break;
                }
                if let Ok(items) = forked.value {
                    for item in items {
                        if let Some(points) = item.ring_points_to_admit {
                            let _admitted = planar_pairs.admit(points);
                        }
                        apply_trimmed_outcome(item, &mut losses, sequences, &mut staged);
                    }
                }
                committed_chunks += 1;
            }
            for chunk in &chunks[committed_chunks..] {
                for entry in *chunk {
                    let outcome = stage_trimmed_entry(
                        entry,
                        &read_ctx,
                        &mut shared_pcurves,
                        PlanarBudgetCheck::Live(&planar_pairs),
                        ctx,
                    )?;
                    apply_trimmed_outcome(outcome, &mut losses, sequences, &mut staged);
                }
            }
        }
    }
    let commit_groups = sewing::build_sewn_groups(staged, &carrier_index, ctx)?;
    drop(carrier_index);
    let mut commit_session = CommitSession::new(ir, ctx, None)?;
    for group in commit_groups {
        match group {
            sewing::SewnGroup::Single(staged) => {
                if commit_session.commit_model(staged.draft)?.is_err() {
                    super::push_geometry_loss(
                        &mut losses,
                        staged.entry,
                        Cause::Undecoded,
                        format_args!("trimmed sheet candidate failed neutral validation"),
                    );
                    continue;
                }
                let stem = crate::ids::Stem::directory(staged.entry.sequence);
                sequences.record_body(&staged.body_id, staged.entry.sequence, &stem);
                sequences.record_face(&staged.face_id, staged.entry.sequence);
                decoded.insert(staged.entry.sequence);
                for dep in staged.dependencies {
                    sequences.record_consumed_dependency(dep);
                }
                boundary_vertex_derivations.extend(staged.derivations);
            }
            sewing::SewnGroup::Multi {
                anchor_sequence,
                body_id,
                faces,
                draft,
                sheet_fallback,
                derivations,
                dependencies,
                fallback_singles,
            } => {
                let committed = if commit_session.commit_model(draft)?.is_ok() {
                    true
                } else if let Some(sheet_draft) = sheet_fallback {
                    commit_session.commit_model(*sheet_draft)?.is_ok()
                } else {
                    false
                };
                if committed {
                    let stem = crate::ids::Stem::directory(anchor_sequence);
                    sequences.record_body(&body_id, anchor_sequence, &stem);
                    for face in &faces {
                        let face_id = crate::ids::face(&crate::ids::Stem::directory(face.sequence));
                        sequences.record_face(&face_id, face.sequence);
                        decoded.insert(face.sequence);
                    }
                    for dep in dependencies {
                        sequences.record_consumed_dependency(dep);
                    }
                    boundary_vertex_derivations.extend(derivations);
                } else {
                    for single in fallback_singles {
                        if commit_session.commit_model(single.draft)?.is_err() {
                            super::push_geometry_loss(
                                &mut losses,
                                single.entry,
                                Cause::Undecoded,
                                format_args!("trimmed sheet candidate failed neutral validation"),
                            );
                            continue;
                        }
                        let stem = crate::ids::Stem::directory(single.entry.sequence);
                        sequences.record_body(&single.body_id, single.entry.sequence, &stem);
                        sequences.record_face(&single.face_id, single.entry.sequence);
                        decoded.insert(single.entry.sequence);
                        for dep in single.dependencies {
                            sequences.record_consumed_dependency(dep);
                        }
                        boundary_vertex_derivations.extend(single.derivations);
                    }
                }
            }
        }
    }

    Ok((
        ProjectionOutcome { decoded, losses },
        boundary_vertex_derivations,
    ))
}

mod sewing;
mod winding;

#[cfg(test)]
mod tests;
