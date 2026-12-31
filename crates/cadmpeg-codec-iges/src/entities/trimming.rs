// SPDX-License-Identifier: Apache-2.0
//! Face-local trimmed-surface projection.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::composite::{
    bounded_nurbs_for_curve, curve_carrier_id, CompositeIndex, Type142CurveSpace,
};
use super::curve_uses::range_ends_at;
use super::geometry::{
    curve_is_line, linear_nurbs_points, linear_samples, planar_polylines_intersect,
    plane_coordinates, source_object, BoundaryEndpoint, BoundaryVertexDerivation,
    BoundaryVertexSourceEndpoint, DeclaredInterval, ProjectionOutcome,
};
use super::{affine_parameter_map, directrix_file_interval, point_position, pointer};
use crate::directory::{DirectoryEntry, UseFlag};
use crate::global::{GlobalTable, ProjectedGlobal, RealPrecision};
use crate::loss::IgesLossCode;
use crate::parameter::pointers::{
    CurveUses, BOUNDARY_SUPPORT, BOUNDED_BOUNDARIES, BOUNDED_COUNT, BOUNDED_SUPPORT,
    CURVE_ON_SURFACE_CURVE, CURVE_ON_SURFACE_PCURVE, CURVE_ON_SURFACE_SUPPORT,
    TRIMMED_INNER_BOUNDARIES, TRIMMED_INNER_COUNT, TRIMMED_OUTER_BOUNDARY, TRIMMED_SUPPORT,
};
use crate::parameter::{ParameterRecord, TokenValue};
use cadmpeg_check::draft::{CommitSession, ModelDraft};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::end_order::{chain_follows, sense_from_inside, EndMisses, EndOrder};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::eval::swept::offset_base;
use cadmpeg_ir::geometry::nurbs::bezier::{self, HomogeneousBezierSpan};
use cadmpeg_ir::geometry::nurbs::bezier::{bezier_blends, bezier_span_count, MAX_BEZIER_BLENDS};
use cadmpeg_ir::geometry::nurbs::homogeneous::{HomogeneousSpline, RANGE_ROUNDING};
use cadmpeg_ir::geometry::nurbs::{NurbsError, NurbsPoles3, NurbsSurface};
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
use cadmpeg_ir::numeric::planar::encloses;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, Face, Loop, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::unknown::part::Cause;
use cadmpeg_ir::CadIr;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

// resource-cap: MAX_BOUNDARY_CLUSTER_ENDPOINTS = 4
pub(super) const MAX_BOUNDARY_CLUSTER_ENDPOINTS: usize = 16_384;

const CLOSED_EDGE_PROBE: f64 = 1.0 / 64.0;

/// The largest distance between the curves of one boundary, as a fraction of
/// the boundary size, that the reader takes as a tolerance.
const BOUNDARY_GAP_FRACTION: f64 = 1.0 / 500.0;

/// The size of a boundary comes from points at these steps of each curve.
const BOUNDARY_EXTENT_STEPS: u32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Preference {
    ModelCurve,
    Either,
    ParameterCurves,
}

impl Preference {
    fn needs_parameter_curves(self) -> bool {
        self != Self::ModelCurve
    }
}

struct BoundarySegment {
    model_curve: Option<u32>,
    pcurves: Vec<u32>,
    sense: Sense,
    preference: Preference,
}

struct BoundaryDefinition {
    surface: u32,
    segments: Vec<BoundarySegment>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PairedSegmentReversal {
    None,
    ReversePcurve,
    ReverseModelCurve,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DroppedAlternatePcurve {
    None,
    Unreadable,
    UnpairedComposite,
}

struct ResolvedBoundarySegment {
    model_curve: Option<CurveId>,
    pcurves: Vec<CurveId>,
    sense: Sense,
    preference: Preference,
    reversal: PairedSegmentReversal,
    dropped_alternate_pcurve: DroppedAlternatePcurve,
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
    fn pcurves_run_backward(&self) -> bool {
        self.pcurve_direction == PcurveDirection::ModelCurve
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PcurveDirection {
    Traversal,
    /// A `SENSE=2` collection runs in the direction of its model-space curve.
    ModelCurve,
    /// A degraded model-space constituent runs opposite its clean pcurve.
    ReversedModelCurve,
    Disagrees,
}

#[derive(Debug)]
enum BoundaryEdgeSelectionError {
    NoBoundedEdge,
    MissingEndpoints,
    InvalidRange,
    Ambiguous,
    PcurveDisagreement,
    Resource(CodecError),
}

impl BoundaryEdgeSelectionError {
    fn non_resource(self) -> Result<&'static str, CodecError> {
        Ok(match self {
            Self::NoBoundedEdge => "boundary model curve has no bounded edge",
            Self::MissingEndpoints => "boundary model-curve endpoints are missing",
            Self::InvalidRange => {
                "boundary model-curve edge range does not evaluate to its vertices"
            }
            Self::Ambiguous => "boundary model curve maps to multiple ambiguous edge occurrences",
            Self::PcurveDisagreement => {
                "curve-on-surface carriers disagree beyond the minimum resolution"
            }
            Self::Resource(error) => return Err(error),
        })
    }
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

fn cluster_boundary_positions(
    positions: &[FinitePoint3],
    tolerance: cadmpeg_ir::scalar::PositiveReal,
) -> Result<Vec<BoundaryVertexCluster>, BoundaryVertexCreationError> {
    let tolerance = tolerance.get();
    let roots = cadmpeg_ir::math::point_grid::PointGrid::<[f64; 3], 3>::of(
        tolerance,
        positions.iter().map(|point| {
            let p = point.get();
            [p.x, p.y, p.z]
        }),
    )
    .joints();
    let mut members_by_root = BTreeMap::<usize, Vec<usize>>::new();
    for (index, root) in roots.into_iter().enumerate() {
        members_by_root.entry(root).or_default().push(index);
    }
    let mut clusters = Vec::new();

    for members in members_by_root.into_values() {
        if members.iter().enumerate().any(|(offset, left)| {
            offset
                .checked_add(1)
                .and_then(|next| members.get(next..))
                .is_some_and(|rest| {
                    rest.iter().any(|right| {
                        !close(positions[*left].get(), positions[*right].get(), tolerance)
                    })
                })
        }) {
            return Err(BoundaryVertexClusterError::NonTransitive.into());
        }
        let representative = members
            .iter()
            .copied()
            .min_by(|left, right| {
                positions[*left]
                    .get()
                    .total_cmp(&positions[*right].get())
                    .then_with(|| left.cmp(right))
            })
            .map(|index| positions[index])
            .ok_or(BoundaryVertexClusterError::NonTransitive)?;
        clusters.push(BoundaryVertexCluster {
            representative,
            members,
        });
    }
    Ok(clusters)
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
            tolerance: Some(
                cadmpeg_ir::scalar::PositiveLength::from_assigned_positive_real(tolerance),
            ),
            ..Vertex::new(vertex_id.clone(), point_id)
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

pub(super) struct PcurveSupport<'a> {
    pub(super) surface_id: &'a SurfaceId,
    pub(super) geometry: &'a SurfaceGeometry,
    pub(super) factor: f64,
}

pub(super) struct PcurveSource<'a> {
    pub(super) entries: &'a crate::directory::SeqIndex<&'a DirectoryEntry>,
    pub(super) records: &'a BTreeMap<u32, &'a ParameterRecord>,
    pub(super) precision: RealPrecision,
}

/// The distance up to which the curves of one boundary agree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BoundaryAgreement {
    /// The Global minimum resolution.
    Resolution,
    /// [`BOUNDARY_GAP_FRACTION`] of the boundary size. The largest distance
    /// that the boundary shows becomes its tolerance.
    Measured,
}

struct BoundaryReading {
    agreement: BoundaryAgreement,
    /// Curves of a boundary lie farther apart than the agreement allows.
    curves_apart: bool,
}

/// The surface whose parameters a parameter curve on `support` states: an
/// offset has the parameters of its support.
fn parameter_support<'a>(
    index: &'a ModelIndex<'_>,
    support: &PcurveSupport<'a>,
) -> PcurveSupport<'a> {
    let base = offset_base(index, support.surface_id).map(|(base, _)| base);
    PcurveSupport {
        surface_id: base.map_or(support.surface_id, |base| &base.id),
        geometry: base.map_or(support.geometry, |base| &base.geometry),
        ..*support
    }
}

#[derive(Clone, Copy)]
enum ProceduralSourceParameterMap {
    NotApplicable,
    Unavailable,
    Mapped([(f64, f64); 2]),
}

/// Whether `surface` is a Type 118 whose source parameters are arc-length
/// fractions that the parameters of its carrier are not. Such a surface states
/// no record bounds.
pub(super) fn parameters_are_arc_lengths(index: &ModelIndex<'_>, surface: &SurfaceId) -> bool {
    index
        .procedural_surface_for_surface(surface.as_str(), cadmpeg_ir::index::StandardIndex)
        .is_some_and(|procedural| {
            matches!(
                procedural.definition(),
                ProceduralSurfaceDefinition::Ruled { .. }
            ) && procedural.record_bounds().is_none()
        })
}

fn procedural_source_parameter_map(
    index: &ModelIndex<'_>,
    support: &PcurveSupport<'_>,
) -> ProceduralSourceParameterMap {
    if parameters_are_arc_lengths(index, support.surface_id) {
        return ProceduralSourceParameterMap::Unavailable;
    }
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
        // A Type 128 states its parameters in the knots of its solved form.
        ProceduralSurfaceDefinition::Exact(_) => {
            return ProceduralSourceParameterMap::NotApplicable
        }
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

/// The map of one parameter of a parameter curve to the parameter of its
/// support. `unit` is divided out before `scale` applies: a curve that ends on
/// the end of its support then stays there, while the rounded quotient of the
/// two could carry it across, where the support has no point.
#[derive(Clone, Copy)]
struct AxisMap {
    unit: f64,
    scale: f64,
    offset: f64,
}

impl AxisMap {
    const IDENTITY: Self = Self {
        unit: 1.0,
        scale: 1.0,
        offset: 0.0,
    };

    fn value(self, value: f64) -> f64 {
        (value / self.unit).mul_add(self.scale, self.offset)
    }

    /// The image of an interval: the images of its ends, widened outward.
    fn interval(self, value: DeclaredInterval) -> Option<DeclaredInterval> {
        let mapped = if self.unit == 1.0 && self.scale == 1.0 && self.offset == 0.0 {
            value
        } else {
            let start = self.value(value.lower_bound());
            let end = self.value(value.upper_bound());
            DeclaredInterval::outward(start.min(end), start.max(end))
        };
        mapped.is_finite().then_some(mapped)
    }
}

fn pcurve_parameter_map(
    source_map: ProceduralSourceParameterMap,
    support: &PcurveSupport<'_>,
) -> Option<[AxisMap; 2]> {
    let unscaled = AxisMap::IDENTITY;
    let per_unit = AxisMap {
        unit: support.factor,
        ..AxisMap::IDENTITY
    };
    match source_map {
        ProceduralSourceParameterMap::Mapped(axes) => {
            let unit = support.factor;
            (unit.is_finite() && unit > 0.0).then(|| {
                axes.map(|(scale, offset)| AxisMap {
                    unit,
                    scale,
                    offset,
                })
            })
        }
        ProceduralSourceParameterMap::Unavailable => None,
        ProceduralSourceParameterMap::NotApplicable => match support.geometry.solved()? {
            SolvedSurfaceGeometry::Plane(_) => Some([unscaled; 2]),
            SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_) => {
                Some([per_unit, unscaled])
            }
            SolvedSurfaceGeometry::Sphere(_)
            | SolvedSurfaceGeometry::Torus(_)
            | SolvedSurfaceGeometry::Nurbs(_) => Some([per_unit; 2]),
            SolvedSurfaceGeometry::Polygonal(_)
            | SolvedSurfaceGeometry::Transformed(_)
            | SolvedSurfaceGeometry::Unknown { .. } => None,
        },
    }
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
    let Some((nurbs, range)) =
        bounded_nurbs_for_curve(index.ir(), curve_id, tolerance, ctx, composite_index)?
    else {
        return Ok(None);
    };
    let support = &parameter_support(index, support);
    let source_map = procedural_source_parameter_map(index, support);
    let Some([u_map, v_map]) = pcurve_parameter_map(source_map, support) else {
        return Ok(None);
    };
    let map_point = |point: FinitePoint3| -> Result<FinitePoint2, NurbsError> {
        let point = point.get();
        let mapped = Point2::new(u_map.value(point.x), v_map.value(point.y));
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

// resource-cap: MAX_PCURVE_PIECES = 4
const MAX_PCURVE_PIECES: usize = 1 << 18;

type CollectedPcurvePieces = Vec<((PcurveGeometry, [f64; 2]), CurveId)>;

struct PcurveCollection<'a, 'ir, 'c> {
    index: &'a ModelIndex<'ir>,
    support: &'a PcurveSupport<'a>,
    tolerance: Option<f64>,
    ctx: &'a DecodeContext<'c>,
    composite_index: Option<&'a CompositeIndex>,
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
                    let Some(next_depth) = depth.checked_add(1) else {
                        return Ok(None);
                    };
                    let Some(child_pieces) = self.collect(&segment.curve, next_depth)? else {
                        return Ok(None);
                    };
                    if pieces
                        .len()
                        .checked_add(child_pieces.len())
                        .is_none_or(|total| total > MAX_PCURVE_PIECES)
                    {
                        return Err(super::composite::CompositeCurveError::PcurvePieceLimit {
                            limit: MAX_PCURVE_PIECES,
                        });
                    }
                    pieces.extend(child_pieces);
                }
                pieces
            }
        };
        if pieces.is_empty() {
            return Ok(None);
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
) -> Option<[(f64, f64); 2]> {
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
            let stated = definition_payload
                .parameter_interval()
                .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints);
            if let Some(interval) = directrix_file_interval(directrix_is_line, stated) {
                u_map = affine_parameter_map(interval, carrier_interval)?;
            }
        }
        ProceduralSurfaceDefinition::Revolution(definition_payload) => {
            let angular_interval = definition_payload.angular_interval().endpoints();
            let angular_parameter_interval = definition_payload
                .angular_parameter_interval()
                .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints);
            let parameter_interval = definition_payload
                .parameter_interval()
                .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints);
            let transposed = definition_payload.transposed();
            {
                let directrix_map =
                    match directrix_file_interval(directrix_is_line, parameter_interval) {
                        Some(interval) => affine_parameter_map(interval, carrier_interval)?,
                        None => (1.0, 0.0),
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
    Some([u_map, v_map])
}

fn native_sequence_from_id(id: &str, prefix: &str) -> Option<u32> {
    let suffix = id.strip_prefix(prefix)?;
    let end = suffix
        .bytes()
        .position(|byte| !byte.is_ascii_digit())
        .unwrap_or(suffix.len());
    (end > 0).then(|| suffix[..end].parse().ok())?
}

pub(super) fn surface_parameter_bound_intervals(
    bounds: Option<[Option<f64>; 4]>,
    surface_id: &SurfaceId,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    precision: RealPrecision,
) -> Option<[Option<DeclaredInterval>; 4]> {
    let bounds = bounds?;
    let mut intervals = bounds.map(|bound| bound.map(|value| DeclaredInterval::around(value, 0.0)));
    let Some(sequence) = native_sequence_from_id(surface_id.as_str(), "iges:model:surface#D")
    else {
        return Some(intervals);
    };
    let Some(entry) = entries.get(sequence).copied() else {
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
        &crate::directory::SeqIndex<&DirectoryEntry>,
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
            let Some(entry) = entries.get(sequence).copied() else {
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
                        .and_then(|index| pointer(record, index))
                    else {
                        return Ok(None);
                    };
                    let Some(child_id) = curve_carrier_id(
                        child_sequence,
                        entries,
                        records,
                        Type142CurveSpace::Parameter,
                    ) else {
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
                let Some(entry) = entries.get(sequence).copied() else {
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
            Some(SolvedCurveGeometry::Line(_)) => {
                let Some(sequence) =
                    native_sequence_from_id(curve_id.as_str(), "iges:model:curve#D")
                else {
                    return Ok(None);
                };
                let Some(entry) = entries.get(sequence).copied() else {
                    return Ok(None);
                };
                if entry.transform != 0 {
                    return Ok(None);
                }
                let Some(record) = records.get(&sequence).copied() else {
                    return Ok(None);
                };
                let mut raw_controls = match entry.entity_type {
                    126 => {
                        match super::geometry::type126_declared_control_points(record, precision) {
                            Some(controls) if !controls.is_empty() => controls,
                            _ => return Ok(None),
                        }
                    }
                    110 => match super::geometry::type110_declared_endpoints(record, precision) {
                        Some(endpoints) => endpoints.to_vec(),
                        None => return Ok(None),
                    },
                    _ => return Ok(None),
                };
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

fn parameter_interval_reaches_bounds(
    value: DeclaredInterval,
    lower: Option<DeclaredInterval>,
    upper: Option<DeclaredInterval>,
) -> bool {
    value.is_finite()
        && lower.is_none_or(|bound| bound.is_finite() && value.upper_bound() >= bound.lower_bound())
        && upper.is_none_or(|bound| bound.is_finite() && value.lower_bound() <= bound.upper_bound())
}

fn source_curve_control_polygon_within_bounds(
    index: &ModelIndex<'_>,
    curve_id: &CurveId,
    support: &PcurveSupport<'_>,
    support_domain: (Option<[Option<DeclaredInterval>; 4]>, [bool; 2], f64),
    tables: (
        &crate::directory::SeqIndex<&DirectoryEntry>,
        &BTreeMap<u32, &ParameterRecord>,
    ),
    precision: RealPrecision,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let (bounds, periodic, resolution) = support_domain;
    let Some(bounds) = bounds else {
        return Ok(true);
    };
    let support = &parameter_support(index, support);
    let source_map = procedural_source_parameter_map(index, support);
    let Some([u_map, v_map]) = pcurve_parameter_map(source_map, support) else {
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
    if controls.is_empty() {
        return Ok(false);
    }
    let limits = admitted_parameter_limits(bounds, periodic);
    let axis_probe = |interval: DeclaredInterval, axis_ok: bool, lim: [f64; 2]| -> f64 {
        let mid = 0.5 * (interval.lower_bound() + interval.upper_bound());
        if axis_ok {
            mid.clamp(lim[0], lim[1])
        } else if interval.upper_bound() < lim[0] {
            interval.upper_bound()
        } else if interval.lower_bound() > lim[1] {
            interval.lower_bound()
        } else {
            mid
        }
    };
    for [u, v, _] in controls {
        let Some(u) = u_map.interval(u) else {
            return Ok(false);
        };
        let Some(v) = v_map.interval(v) else {
            return Ok(false);
        };
        let u_ok = parameter_interval_reaches_bounds(u, bounds[0], bounds[1]);
        let v_ok = parameter_interval_reaches_bounds(v, bounds[2], bounds[3]);
        if u_ok && v_ok {
            continue;
        }
        let Some(limits) = limits else {
            return Ok(false);
        };
        let pair = [
            axis_probe(u, u_ok, limits[0]),
            axis_probe(v, v_ok, limits[1]),
        ];
        if !pcurve_point_excess_is_coincident(
            index,
            support.surface_id,
            pair,
            limits,
            resolution,
            ctx,
        )? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn linear_pcurve_points(
    geometry: &PcurveGeometry,
    range: [f64; 2],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<[f64; 2]>>, CodecError> {
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return Ok(None);
    };
    linear_samples(
        nurbs.degree(),
        nurbs.knots(),
        nurbs.pole_rows(),
        nurbs.periodic(),
        range,
        |weight| weight != 1.0,
        |parameter| {
            Ok(finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::pcurve_uv(ctx, geometry, parameter),
            )?)?
            .map(|point| [point.u, point.v]))
        },
    )
}

/// Continues `target` with `path`, which starts where `target` ends.
fn append_path<T: Copy>(target: &mut Vec<T>, path: Vec<T>, joins: impl Fn(T, T) -> bool) -> bool {
    let Some(first) = path.first().copied() else {
        return false;
    };
    match target.last() {
        None => target.extend(path),
        Some(last) if joins(*last, first) => target.extend(path.into_iter().skip(1)),
        Some(_) => return false,
    }
    true
}

fn close_ring<T: Copy>(points: &mut [T], joins: impl Fn(T, T) -> bool) {
    if let (Some(first), Some(last)) = (points.first().copied(), points.last_mut()) {
        if joins(first, *last) {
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
    let joins = |left, right| close(left, right, closure_tolerance);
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
                let Some(points) =
                    linear_nurbs_points(nurbs, range.get(), |weight| weight != 1.0, ctx)?
                else {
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
        if !append_path(&mut points, curve_points, joins) {
            return Ok(None);
        }
    }
    close_ring(&mut points, joins);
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
        let joins = |left: [f64; 2], right: [f64; 2]| {
            (left[0] - right[0]).hypot(left[1] - right[1]) <= closure_tolerance
        };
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
                if !append_path(&mut item_points, points, joins) {
                    return Ok(None);
                }
            }
            if item.pcurves_run_backward() {
                item_points.reverse();
            }
            if !append_path(&mut parameter_points, item_points, joins) {
                return Ok(None);
            }
        }
        close_ring(&mut parameter_points, joins);
        Ok(Some(LinearBoundaryGeometry::Parameter(parameter_points)))
    } else {
        Ok(Some(LinearBoundaryGeometry::Model(model_coordinates)))
    }
}

type UseRanges = Vec<Vec<Option<cadmpeg_ir::scalar::DirectedParameterRange>>>;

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
                    cadmpeg_ir::scalar::DirectedParameterRange::new([*end, *start])
                        .map(Some)
                        .map_err(|_| {
                            "a parameter curve has no interval whose reversal a use can state"
                        })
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
        if points.len() < 4
            || points
                .iter()
                .flatten()
                .any(|coordinate| !coordinate.is_finite())
            || !super::geometry::closed_polyline_is_simple(&points, &points, 0.0, |point| {
                cadmpeg_ir::math::Point3::new(point[0], point[1], 0.0)
            })
        {
            return Err(NonSimpleRing);
        }
        Ok(Self(points))
    }

    fn first(&self) -> [f64; 2] {
        self.0[0]
    }

    fn interior(&self) -> &[[f64; 2]] {
        self.0.split_last().map_or(&[], |(_, rest)| rest)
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
    encloses(ring.interior().iter().copied(), point)
}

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
        let Some(rest) = left_index.checked_add(1).and_then(|next| rings.get(next..)) else {
            continue;
        };
        for right in rest {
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

#[cfg(test)]
fn pcurve_within_declared_bounds(
    geometry: &PcurveGeometry,
    range: [f64; 2],
    bounds: Option<[Option<f64>; 4]>,
    periodic: [bool; 2],
) -> bool {
    let bounds = bounds
        .map(|bounds| bounds.map(|bound| bound.map(|value| DeclaredInterval::around(value, 0.0))));
    pcurve_declared_interval_bounds(geometry, range, bounds, periodic) == PcurveBounds::Within
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PcurveBounds {
    Within,
    Outside,
    /// Restricting its Bézier spans would exceed [`MAX_BEZIER_BLENDS`].
    Unchecked,
}

#[allow(dead_code)]
impl PcurveBounds {
    /// The reading of two curves of one boundary: one outside outweighs one
    /// unchecked, which outweighs one within.
    pub(super) fn worse(self, other: Self) -> Self {
        match (self, other) {
            (Self::Outside, _) | (_, Self::Outside) => Self::Outside,
            (Self::Unchecked, _) | (_, Self::Unchecked) => Self::Unchecked,
            (Self::Within, Self::Within) => Self::Within,
        }
    }

    /// Notes `use_kind` as the first use outside or unchecked.
    pub(super) fn note(
        self,
        use_kind: &'static str,
        outside: &mut Option<&'static str>,
        unchecked: &mut Option<&'static str>,
    ) {
        let slot = match self {
            Self::Within => return,
            Self::Outside => outside,
            Self::Unchecked => unchecked,
        };
        slot.get_or_insert(use_kind);
    }
}

type SharedPcurveGeometry = Result<Option<Vec<((PcurveGeometry, [f64; 2]), CurveId)>>, String>;

#[derive(Default)]
struct SharedPcurves {
    geometry: BTreeMap<(CurveId, u32), SharedPcurveGeometry>,
    bounds: BTreeMap<(CurveId, u32), PcurveBounds>,
}

impl SharedPcurves {
    /// The parameter curves that the curve `curve_id` states on the support
    /// surface `surface_sequence`, or the reason why it states none.
    fn resolve(
        &mut self,
        shared_ctx: &TrimmingReadContext<'_, '_, '_>,
        support: &PcurveSupport<'_>,
        (curve_id, surface_sequence): (&CurveId, u32),
        ctx: &DecodeContext<'_>,
    ) -> Result<SharedPcurveGeometry, CodecError> {
        let slot = match (self.geometry).entry((curve_id.clone(), surface_sequence)) {
            Entry::Occupied(resolved) => return Ok(resolved.get().clone()),
            Entry::Vacant(slot) => slot,
        };
        let index = shared_ctx
            .composite_index
            .get_or_init(|| CompositeIndex::from_ir(shared_ctx.ir));
        let resolved = match (PcurveCollection {
            index: shared_ctx.carrier_index,
            support,
            tolerance: Some(shared_ctx.global.minimum_resolution_mm()),
            ctx,
            composite_index: Some(index),
            collected: BTreeMap::new(),
        })
        .collect(curve_id, 0)
        {
            Ok(resolved) => Ok(resolved),
            Err(error) => Err(error.non_resource()?.to_string()),
        };
        Ok(slot.insert(resolved).clone())
    }
}

#[cfg(test)]
thread_local! {
    static SUPPORT_BOUNDS_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn revolution_circular_arc_start_angle(
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
) -> Option<(usize, f64)> {
    let base_surface_id = offset_base(index, surface_id).map_or(surface_id, |(base, _)| &base.id);
    let procedural = index.procedural_surface_for_surface(
        base_surface_id.as_str(),
        cadmpeg_ir::index::StandardIndex,
    )?;
    let ProceduralSurfaceDefinition::Revolution(definition) = procedural.definition() else {
        return None;
    };
    let directrix_sequence =
        native_sequence_from_id(definition.directrix().as_str(), "iges:model:curve#D")?;
    let directrix_entry = entries.get(directrix_sequence).copied()?;
    if directrix_entry.entity_type != 100 || directrix_entry.form != 0 {
        return None;
    }
    let record = records.get(&directrix_sequence).copied()?;
    let (center_x, center_y) = (record.number(2)?, record.number(3)?);
    let (start_x, start_y) = (record.number(4)?, record.number(5)?);
    let (dx, dy) = (start_x - center_x, start_y - center_y);
    if !dx.is_finite() || !dy.is_finite() || dx.hypot(dy) == 0.0 {
        return None;
    }
    let start_angle = dy.atan2(dx);
    start_angle
        .is_finite()
        .then_some((usize::from(*definition.transposed()), start_angle))
}

#[derive(Clone, Copy, Debug)]
struct AxisAffine {
    source_axis: usize,
    scale: f64,
    offset: f64,
}

impl AxisAffine {
    fn apply(self, point: Point2) -> f64 {
        let coord = if self.source_axis == 0 {
            point.u
        } else {
            point.v
        };
        coord.mul_add(self.scale, self.offset)
    }
}

#[derive(Clone, Copy, Debug)]
struct PcurveRemap {
    u: AxisAffine,
    v: AxisAffine,
    verify_interior: bool,
}

impl PcurveRemap {
    fn axis_shift(axis: usize, offset: f64) -> Self {
        match axis {
            0 => Self {
                u: AxisAffine {
                    source_axis: 0,
                    scale: 1.0,
                    offset,
                },
                v: AxisAffine {
                    source_axis: 1,
                    scale: 1.0,
                    offset: 0.0,
                },
                verify_interior: false,
            },
            _ => Self {
                u: AxisAffine {
                    source_axis: 0,
                    scale: 1.0,
                    offset: 0.0,
                },
                v: AxisAffine {
                    source_axis: 1,
                    scale: 1.0,
                    offset,
                },
                verify_interior: false,
            },
        }
    }
}

/// Legacy Type 120 parameter curves sometimes store the revolution angle
/// normalized over `[0, 2]` on `u` and the directrix parameter on `v` (swapped
/// relative to IGES 5.3 §4.18). Returns the affine remap from the already
/// mapped `(u, v)` coordinates back through raw coordinates to neutral
/// `(u, v)`.
fn swapped_normalized_revolution_remap(
    index: &ModelIndex<'_>,
    support: &PcurveSupport<'_>,
) -> Option<PcurveRemap> {
    let support = parameter_support(index, support);
    let base_surface_id =
        offset_base(index, support.surface_id).map_or(support.surface_id, |(base, _)| &base.id);
    let procedural = index.procedural_surface_for_surface(
        base_surface_id.as_str(),
        cadmpeg_ir::index::StandardIndex,
    )?;
    let ProceduralSurfaceDefinition::Revolution(definition) = procedural.definition() else {
        return None;
    };
    let [angle_start, angle_end] = definition.angular_interval().endpoints();
    let angle_span = angle_end - angle_start;
    if !angle_start.is_finite()
        || !angle_end.is_finite()
        || angle_span <= 0.0
        || angle_span > std::f64::consts::TAU + super::curve_conversion::ANGULAR_TOLERANCE
    {
        return None;
    }
    let [u_map, v_map] =
        pcurve_parameter_map(procedural_source_parameter_map(index, &support), &support)?;
    if !u_map.scale.is_finite()
        || u_map.scale == 0.0
        || !v_map.scale.is_finite()
        || v_map.scale == 0.0
        || !u_map.unit.is_finite()
        || u_map.unit <= 0.0
        || !v_map.unit.is_finite()
        || v_map.unit <= 0.0
    {
        return None;
    }
    let transposed = *definition.transposed();
    let dir_map = if transposed { v_map } else { u_map };
    // Source u (in [0, 2]) is always on axis 0 (mapped by u_map) and source v is
    // always on axis 1 (mapped by v_map); the geometry length unit cancels map.unit:
    //   source_u = (point.u - u_map.offset) / u_map.scale
    //   source_v = (point.v - v_map.offset) / v_map.scale
    // Map source_u linearly onto [angle_start, angle_end] and source_v onto the
    // neutral directrix interval.
    let dir_scale = dir_map.scale / v_map.scale;
    let dir_offset = dir_map.offset - dir_scale * v_map.offset;
    let ang_scale = (angle_span / 2.0) / u_map.scale;
    let ang_offset = angle_start - ang_scale * u_map.offset;
    let dir_affine = AxisAffine {
        source_axis: 1,
        scale: dir_scale,
        offset: dir_offset,
    };
    let ang_affine = AxisAffine {
        source_axis: 0,
        scale: ang_scale,
        offset: ang_offset,
    };
    if !dir_scale.is_finite()
        || !dir_offset.is_finite()
        || !ang_scale.is_finite()
        || !ang_offset.is_finite()
    {
        return None;
    }
    let (u, v) = if transposed {
        (ang_affine, dir_affine)
    } else {
        (dir_affine, ang_affine)
    };
    Some(PcurveRemap {
        u,
        v,
        verify_interior: true,
    })
}

fn remap_pcurve(geometry: &PcurveGeometry, remap: PcurveRemap) -> Option<PcurveGeometry> {
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return None;
    };
    let mut remapped = nurbs.clone();
    remapped
        .try_map_control_points_in_place(|point| {
            let p = point.get();
            let moved = Point2::new(remap.u.apply(p), remap.v.apply(p));
            FinitePoint2::new(moved).ok_or(())
        })
        .ok()?;
    Some(PcurveGeometry::Nurbs { nurbs: remapped })
}

pub(super) fn pcurve_bounds_on_support_with_source(
    index: &ModelIndex<'_>,
    support: &PcurveSupport<'_>,
    curve_id: &CurveId,
    (geometry, range): (&PcurveGeometry, [f64; 2]),
    (bounds, periodic, resolution): (Option<[Option<DeclaredInterval>; 4]>, [bool; 2], f64),
    source: &PcurveSource<'_>,
    ctx: &DecodeContext<'_>,
) -> Result<PcurveBounds, CodecError> {
    let declared = pcurve_declared_interval_bounds(geometry, range, bounds, periodic);
    if declared == PcurveBounds::Within {
        return Ok(PcurveBounds::Within);
    }
    let polygon_within = source_curve_control_polygon_within_bounds(
        index,
        curve_id,
        support,
        (bounds, periodic, resolution),
        (source.entries, source.records),
        source.precision,
        ctx,
    )?;
    if polygon_within
        || (declared == PcurveBounds::Outside
            && pcurve_excess_is_coincident(
                index,
                support.surface_id,
                (geometry, range),
                (bounds, periodic),
                resolution,
                ctx,
            )?)
    {
        Ok(PcurveBounds::Within)
    } else {
        Ok(declared)
    }
}

pub(super) fn pcurve_bounds_on_support(
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
    (geometry, range): (&PcurveGeometry, [f64; 2]),
    (bounds, periodic): (Option<[Option<DeclaredInterval>; 4]>, [bool; 2]),
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<PcurveBounds, CodecError> {
    let result = pcurve_declared_interval_bounds(geometry, range, bounds, periodic);
    if result == PcurveBounds::Outside
        && pcurve_excess_is_coincident(
            index,
            surface_id,
            (geometry, range),
            (bounds, periodic),
            resolution,
            ctx,
        )?
    {
        Ok(PcurveBounds::Within)
    } else {
        Ok(result)
    }
}

type CollectedArcBoundary = (
    usize,
    f64,
    Vec<(ResolvedBoundarySegment, Vec<(PcurveGeometry, [f64; 2])>)>,
);

struct ArcShiftSearch<'s, 'a, 'idx, 'entry> {
    shared_ctx: &'s TrimmingReadContext<'a, 'idx, 'entry>,
    shared_pcurves: &'s mut SharedPcurves,
    stem: &'s crate::ids::Stem,
    surface_sequence: u32,
    surface_id: &'s SurfaceId,
    support_geometry: &'s SurfaceGeometry,
    support_parameter_intervals: Option<[Option<DeclaredInterval>; 4]>,
    periodic_parameters: [bool; 2],
    boundary_sequences: &'s [u32],
    reading_agreement: BoundaryAgreement,
    carrier_agreement_tolerance: f64,
    factor: f64,
}

impl ArcShiftSearch<'_, '_, '_, '_> {
    fn find_unique(&mut self, ctx: &DecodeContext<'_>) -> Result<Option<PcurveRemap>, CodecError> {
        let mut collected_boundaries = Vec::with_capacity(self.boundary_sequences.len());
        for (boundary_index, sequence) in self.boundary_sequences.iter().copied().enumerate() {
            let Some(boundary) = self.shared_ctx.boundaries.get(&sequence) else {
                return Ok(None);
            };
            if boundary.surface != self.surface_sequence {
                return Ok(None);
            }
            let (expanded, boundary_tolerance) =
                (self.shared_ctx).boundary_segments(boundary, self.reading_agreement, ctx)?;
            let mut segments = Vec::with_capacity(expanded.len());
            for segment in expanded {
                let mut pcurves = Vec::new();
                for pcurve_id in &segment.pcurves {
                    let resolved = self.shared_pcurves.resolve(
                        self.shared_ctx,
                        &PcurveSupport {
                            surface_id: self.surface_id,
                            geometry: self.support_geometry,
                            factor: self.factor,
                        },
                        (pcurve_id, self.surface_sequence),
                        ctx,
                    )?;
                    match resolved {
                        Ok(Some(pieces)) => {
                            pcurves.extend(pieces.into_iter().map(|(geom_range, _)| geom_range));
                        }
                        Ok(None) | Err(_) => return Ok(None),
                    }
                }
                segments.push((segment, pcurves));
            }
            collected_boundaries.push((boundary_index, boundary_tolerance, segments));
        }

        if let Some((shift_axis, start_angle)) = revolution_circular_arc_start_angle(
            self.shared_ctx.carrier_index,
            self.surface_id,
            self.shared_ctx.entries,
            self.shared_ctx.records,
        ) {
            let mut accepted = Vec::new();
            for turns in [-1_i32, 0, 1] {
                let offset = -(start_angle + f64::from(turns) * std::f64::consts::TAU);
                if !offset.is_finite()
                    || offset == 0.0
                    || super::curve_conversion::angularly_equal(offset, 0.0)
                {
                    continue;
                }
                let remap = PcurveRemap::axis_shift(shift_axis, offset);
                if self.remap_matches_all(&collected_boundaries, remap, ctx)? {
                    accepted.push(remap);
                }
            }
            if accepted.len() == 1 {
                return Ok(Some(accepted[0]));
            }
        }

        let support = PcurveSupport {
            surface_id: self.surface_id,
            geometry: self.support_geometry,
            factor: self.factor,
        };
        if let Some(remap) =
            swapped_normalized_revolution_remap(self.shared_ctx.carrier_index, &support)
        {
            if self.remap_matches_all(&collected_boundaries, remap, ctx)? {
                return Ok(Some(remap));
            }
        }
        Ok(None)
    }

    fn remap_matches_all(
        &self,
        boundaries: &[CollectedArcBoundary],
        remap: PcurveRemap,
        ctx: &DecodeContext<'_>,
    ) -> Result<bool, CodecError> {
        let mut saw_pcurve = false;
        let mut saw_verified_model = false;
        for (boundary_index, boundary_tolerance, segments) in boundaries {
            for (resolved_index, (segment, raw_pcurves)) in segments.iter().enumerate() {
                if raw_pcurves.is_empty() {
                    continue;
                }
                saw_pcurve = true;
                let mut shifted_pcurves = Vec::with_capacity(raw_pcurves.len());
                for (geometry, range) in raw_pcurves {
                    let Some(shifted) = remap_pcurve(geometry, remap) else {
                        return Ok(false);
                    };
                    if pcurve_bounds_on_support(
                        self.shared_ctx.carrier_index,
                        self.surface_id,
                        (&shifted, *range),
                        (self.support_parameter_intervals, self.periodic_parameters),
                        self.carrier_agreement_tolerance,
                        ctx,
                    )? != PcurveBounds::Within
                    {
                        return Ok(false);
                    }
                    shifted_pcurves.push((shifted, *range));
                }
                if let Some(model_curve_id) = &segment.model_curve {
                    let boundary_match = BoundaryMatch {
                        surface_id: self.surface_id,
                        pcurves: &shifted_pcurves,
                        sense: segment.sense,
                        tolerance: self.carrier_agreement_tolerance,
                        pcurve_tolerance: *boundary_tolerance,
                        parameter_curves_authoritative: segment.preference.needs_parameter_curves(),
                        reversal: segment.reversal,
                    };
                    let selection = if let Some(candidates) =
                        self.shared_ctx.edges_by_curve.get(model_curve_id)
                    {
                        select_boundary_edge(
                            candidates,
                            self.shared_ctx.carrier_index,
                            boundary_match,
                            ctx,
                        )
                    } else if let Some((edge, start, end)) = synthesize_bounded_edge_for_curve(
                        self.shared_ctx.carrier_index,
                        model_curve_id,
                        &self.stem.slot(*boundary_index).slot(resolved_index),
                        ctx,
                    )? {
                        select_boundary_edge_from_resolved(
                            vec![(&edge, start, end)],
                            self.shared_ctx.carrier_index,
                            boundary_match,
                            ctx,
                        )
                    } else {
                        return Ok(false);
                    };
                    match selection {
                        Ok((_, _, _, direction)) if direction != PcurveDirection::Disagrees => {}
                        Ok(_) => return Ok(false),
                        Err(error) => {
                            error.non_resource()?;
                            return Ok(false);
                        }
                    }
                    if remap.verify_interior
                        && !self.pcurve_interior_matches_model_curve(
                            &shifted_pcurves,
                            model_curve_id,
                            *boundary_tolerance,
                            ctx,
                        )?
                    {
                        return Ok(false);
                    }
                    saw_verified_model = true;
                }
            }
        }
        Ok(saw_pcurve && (!remap.verify_interior || saw_verified_model))
    }

    fn pcurve_interior_matches_model_curve(
        &self,
        pcurves: &[(PcurveGeometry, [f64; 2])],
        model_curve_id: &CurveId,
        tolerance: f64,
        ctx: &DecodeContext<'_>,
    ) -> Result<bool, CodecError> {
        const MODEL_SAMPLES: u32 = 256;
        const EXTRA_KNOT_SAMPLES: usize = 512;
        const PCURVE_SPAN_SAMPLES: usize = 128;
        const INV_PHI: f64 = 0.618_033_988_749_894_9;
        const REFINE_STEPS: u32 = 24;

        let index = self.shared_ctx.carrier_index;
        let Some(curve) = index.curves(model_curve_id.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            return Ok(false);
        };
        let ranges: Vec<[f64; 2]> = self
            .shared_ctx
            .edges_by_curve
            .get(model_curve_id)
            .into_iter()
            .flatten()
            .filter_map(|edge| edge.param_range())
            .map(cadmpeg_ir::scalar::FiniteVector::get)
            .collect();
        let ranges = if ranges.is_empty() {
            match curve.parameter_range {
                Some(range) => vec![range.endpoints()],
                None => return Ok(false),
            }
        } else {
            ranges
        };
        let interior_knots: Vec<f64> = match curve.geometry.solved() {
            Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
                let mut knots = Vec::new();
                for &knot in nurbs.knots() {
                    if knots.last().copied() != Some(knot) {
                        knots.push(knot);
                    }
                    if knots.len() >= EXTRA_KNOT_SAMPLES {
                        break;
                    }
                }
                knots
            }
            _ => Vec::new(),
        };
        let mut polylines = Vec::with_capacity(ranges.len());
        for [start, end] in ranges {
            let params_cap = 257_usize
                .checked_add(interior_knots.len())
                .ok_or_else(|| CodecError::malformed("curve sample count overflows usize"))?;
            let mut params = Vec::with_capacity(params_cap);
            for step in 0..=MODEL_SAMPLES {
                params.push(start + (end - start) * (f64::from(step) / f64::from(MODEL_SAMPLES)));
            }
            for &knot in &interior_knots {
                if knot > start && knot < end {
                    params.push(knot);
                }
            }
            params.sort_by(f64::total_cmp);
            params.dedup();
            let mut pts = Vec::with_capacity(params.len());
            for t in params {
                if let Some(pt) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::curve_point(ctx, &curve.geometry, t),
                )?)? {
                    pts.push((t, pt.get()));
                }
            }
            if !pts.is_empty() {
                polylines.push(pts);
            }
        }
        if polylines.is_empty() {
            return Ok(false);
        }
        let eval_dist = |target: Point3, t: f64| -> Result<f64, CodecError> {
            Ok(finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::curve_point(ctx, &curve.geometry, t),
            )?)?
            .map_or(f64::INFINITY, |p| target.distance(p.get())))
        };
        for (geometry, [t0, t1]) in pcurves {
            let mut breakpoints = vec![*t0];
            if let PcurveGeometry::Nurbs { nurbs } = geometry {
                let mut interior = Vec::new();
                for &knot in nurbs.knots() {
                    if knot > *t0 && knot < *t1 && interior.last().copied() != Some(knot) {
                        interior.push(knot);
                    }
                }
                if interior.len() <= PCURVE_SPAN_SAMPLES {
                    breakpoints.extend(interior);
                } else if let Some(stride) = interior
                    .len()
                    .checked_sub(1_usize)
                    .and_then(|n| n.checked_div(PCURVE_SPAN_SAMPLES))
                    .and_then(|q| q.checked_add(1_usize))
                {
                    breakpoints.extend(interior.into_iter().step_by(stride));
                } else {
                    breakpoints.extend(interior);
                }
            }
            breakpoints.push(*t1);
            let fracs: &[f64] = if breakpoints.len() <= 17 {
                &[0.25_f64, 0.5, 0.75]
            } else {
                &[0.5_f64]
            };
            for span in breakpoints.windows(2) {
                for &frac in fracs {
                    let t = span[0] + (span[1] - span[0]) * frac;
                    let Some(pt) = mapped_pcurve_point(
                        index,
                        self.surface_id,
                        geometry,
                        t,
                        self.carrier_agreement_tolerance,
                        ctx,
                    )?
                    else {
                        return Ok(false);
                    };
                    let pt = pt.get();
                    let mut best_vertex = f64::INFINITY;
                    let mut best_chord = f64::INFINITY;
                    let mut best_seg: Option<(usize, usize)> = None;
                    for (poly_idx, pts) in polylines.iter().enumerate() {
                        if pts.len() == 1 {
                            best_vertex = best_vertex.min(pt.distance(pts[0].1));
                            best_chord = best_chord.min(best_vertex);
                        } else {
                            for (seg_idx, pair) in pts.windows(2).enumerate() {
                                best_vertex = best_vertex
                                    .min(pt.distance(pair[0].1))
                                    .min(pt.distance(pair[1].1));
                                let d = pt.segment_distance(pair[0].1, pair[1].1);
                                if d < best_chord {
                                    best_chord = d;
                                    best_seg = Some((poly_idx, seg_idx));
                                }
                            }
                        }
                    }
                    if best_vertex.is_finite() && best_vertex <= tolerance {
                        continue;
                    }
                    if let Some((poly_idx, seg_idx)) = best_seg {
                        let pts = &polylines[poly_idx];
                        let lo_seg = if seg_idx >= 1 { seg_idx.abs_diff(1) } else { 0 };
                        let max_seg = pts.len().checked_sub(2).ok_or_else(|| {
                            CodecError::malformed("curve polyline has fewer than two points")
                        })?;
                        let hi_seg = seg_idx
                            .checked_add(1)
                            .map_or(max_seg, |next| next.min(max_seg));
                        let end_idx = hi_seg.checked_add(2).ok_or_else(|| {
                            CodecError::malformed("curve polyline index overflows usize")
                        })?;
                        let slice = pts.get(lo_seg..end_idx).ok_or_else(|| {
                            CodecError::malformed("curve polyline range out of bounds")
                        })?;
                        for pair in slice.windows(2) {
                            let mut lo = pair[0].0;
                            let mut hi = pair[1].0;
                            let mut m1 = hi - (hi - lo) * INV_PHI;
                            let mut m2 = lo + (hi - lo) * INV_PHI;
                            let mut d1 = eval_dist(pt, m1)?;
                            let mut d2 = eval_dist(pt, m2)?;
                            best_vertex = best_vertex.min(d1).min(d2);
                            for _ in 0..REFINE_STEPS {
                                if best_vertex <= tolerance {
                                    break;
                                }
                                if d1 < d2 {
                                    hi = m2;
                                    m2 = m1;
                                    d2 = d1;
                                    m1 = hi - (hi - lo) * INV_PHI;
                                    d1 = eval_dist(pt, m1)?;
                                    best_vertex = best_vertex.min(d1);
                                } else {
                                    lo = m1;
                                    m1 = m2;
                                    d1 = d2;
                                    m2 = lo + (hi - lo) * INV_PHI;
                                    d2 = eval_dist(pt, m2)?;
                                    best_vertex = best_vertex.min(d2);
                                }
                            }
                            if best_vertex <= tolerance {
                                break;
                            }
                        }
                    }
                    if !best_vertex.is_finite() || best_vertex > tolerance {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }
}

fn pcurve_declared_interval_bounds(
    geometry: &PcurveGeometry,
    range: [f64; 2],
    bounds: Option<[Option<DeclaredInterval>; 4]>,
    periodic: [bool; 2],
) -> PcurveBounds {
    #[cfg(test)]
    SUPPORT_BOUNDS_CHECKS.with(|checks| checks.set(checks.get() + 1));
    let Some(bounds) = bounds else {
        return PcurveBounds::Within;
    };
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return PcurveBounds::Outside;
    };
    let Some(degree) = usize::try_from(nurbs.degree()).ok() else {
        return PcurveBounds::Outside;
    };
    if !range[0].is_finite() || !range[1].is_finite() || range[0] >= range[1] {
        return PcurveBounds::Outside;
    }
    let knots = nurbs.knots();
    let span_count = knots
        .get(degree)
        .zip(knots.get(nurbs.pole_rows().count()))
        .map_or(1, |(start, end)| bezier_span_count(knots, [*start, *end]));
    if bezier_blends(span_count, degree).is_none_or(|blends| blends > MAX_BEZIER_BLENDS) {
        return PcurveBounds::Unchecked;
    }
    if pcurve_within_intervals(nurbs, range, bounds, periodic) {
        PcurveBounds::Within
    } else {
        PcurveBounds::Outside
    }
}

/// The Bézier span between each two knots of `nurbs` inside `range`, in
/// parameter order. `None` where a weight is not positive, `range` is empty
/// or reversed, or an end of it lies outside the knot domain.
fn restricted_pcurve_spans(
    nurbs: &PcurveNurbs,
    range: [f64; 2],
) -> Option<Vec<HomogeneousBezierSpan>> {
    let spline = HomogeneousSpline::from(nurbs);
    if spline.poles().iter().any(|pole| pole[3] <= 0.0) {
        return None;
    }
    spline
        .restricted(range, RANGE_ROUNDING)
        .ok()?
        .bezier_spans()
}

fn admitted_parameter_limits(
    bounds: [Option<DeclaredInterval>; 4],
    periodic: [bool; 2],
) -> Option<[[f64; 2]; 2]> {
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
    let limits = |lower, upper, periodic| {
        let (lower, upper) = expand_periodic(lower, upper, periodic)?;
        [lower, upper]
            .into_iter()
            .flatten()
            .all(DeclaredInterval::is_finite)
            .then(|| {
                [
                    lower.map_or(f64::NEG_INFINITY, DeclaredInterval::lower_bound),
                    upper.map_or(f64::INFINITY, DeclaredInterval::upper_bound),
                ]
            })
    };
    Some([
        limits(bounds[0], bounds[1], periodic[0])?,
        limits(bounds[2], bounds[3], periodic[1])?,
    ])
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HullRefinement {
    /// Stop refining a span once all of its control points lie strictly beyond
    /// one side of the parameter limits (the convex hull proves it is outside).
    StopWhenOutside,
    /// Refine any span that leaves the parameter limits down to the depth cap
    /// so every remaining control point closely bounds the curve itself.
    RefineToDepth,
}

fn project_pcurve_control(&[u, v, _, weight]: &[f64; 4]) -> Option<[f64; 2]> {
    (weight.is_finite() && weight > 0.0)
        .then(|| [u / weight, v / weight])
        .filter(|pair| pair.iter().all(|value| value.is_finite()))
}

/// The parameter pairs of the control hull of `nurbs` over `range`, subdividing
/// Bézier spans that leave `limits` up to a bounded depth so exact curve bounds
/// are separated from coarse control-polygon overshoot.
fn refined_pcurve_hull(
    nurbs: &PcurveNurbs,
    range: [f64; 2],
    limits: [[f64; 2]; 2],
    mode: HullRefinement,
) -> Option<Vec<[f64; 2]>> {
    // resource-cap: MAX_SUBDIV_DEPTH = 4
    const MAX_SUBDIV_DEPTH: u8 = 10;
    // resource-cap: MAX_SUBDIV_SPANS = 4
    const MAX_SUBDIV_SPANS: usize = 1024;

    let spans = restricted_pcurve_spans(nurbs, range)?;
    let mut queue: VecDeque<(Vec<[f64; 4]>, u8)> =
        spans.into_iter().map(|span| (span.controls, 0)).collect();
    let mut hull = Vec::new();
    let mut subdivisions = 0_usize;
    let axis_excess = |pair: [f64; 2], axis: usize| {
        (limits[axis][0] - pair[axis])
            .max(pair[axis] - limits[axis][1])
            .max(0.0)
    };
    while let Some((controls, depth)) = queue.pop_front() {
        let points: Vec<[f64; 2]> = controls
            .iter()
            .map(project_pcurve_control)
            .collect::<Option<Vec<_>>>()?;
        let all_within = points.iter().all(|&pair| pair == clamped(pair, limits));
        if all_within {
            hull.extend(points);
            continue;
        }
        let all_beyond_one_side = (0..2).any(|axis| {
            points.iter().all(|pair| pair[axis] < limits[axis][0])
                || points.iter().all(|pair| pair[axis] > limits[axis][1])
        });
        let stop_beyond = all_beyond_one_side
            && match mode {
                HullRefinement::StopWhenOutside => true,
                HullRefinement::RefineToDepth => (0..2).all(|axis| {
                    let end_max = points
                        .first()
                        .zip(points.last())
                        .map_or(0.0, |(&first, &last)| {
                            axis_excess(first, axis).max(axis_excess(last, axis))
                        });
                    points
                        .iter()
                        .all(|&pair| axis_excess(pair, axis) <= end_max)
                }),
            };
        let endpoints_within = mode != HullRefinement::StopWhenOutside
            || points
                .first()
                .zip(points.last())
                .is_some_and(|(&first, &last)| {
                    first == clamped(first, limits) && last == clamped(last, limits)
                });
        if !stop_beyond
            && endpoints_within
            && controls.len() >= 3
            && depth < MAX_SUBDIV_DEPTH
            && subdivisions < MAX_SUBDIV_SPANS
        {
            let [left, right] = bezier::split(&controls, 0.5);
            subdivisions = subdivisions.checked_add(1)?;
            let next_depth = depth.checked_add(1)?;
            queue.push_back((left, next_depth));
            queue.push_back((right, next_depth));
            continue;
        }
        hull.extend(points);
    }
    Some(hull)
}

fn pcurve_within_intervals(
    nurbs: &PcurveNurbs,
    range: [f64; 2],
    bounds: [Option<DeclaredInterval>; 4],
    periodic: [bool; 2],
) -> bool {
    let Some(limits) = admitted_parameter_limits(bounds, periodic) else {
        return false;
    };
    refined_pcurve_hull(nurbs, range, limits, HullRefinement::StopWhenOutside)
        .is_some_and(|hull| hull.into_iter().all(|pair| pair == clamped(pair, limits)))
}

fn clamped(pair: [f64; 2], limits: [[f64; 2]; 2]) -> [f64; 2] {
    std::array::from_fn(|axis| pair[axis].max(limits[axis][0]).min(limits[axis][1]))
}

fn pcurve_point_excess_is_coincident(
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
    pair: [f64; 2],
    limits: [[f64; 2]; 2],
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let edge = clamped(pair, limits);
    if edge == pair {
        return Ok(true);
    }
    let inner = std::array::from_fn(|axis| edge[axis] - (pair[axis] - edge[axis]));
    if inner != clamped(inner, limits) {
        return Ok(false);
    }
    let point = |[u, v]: [f64; 2]| {
        finite_or_refusal(cadmpeg_ir::eval::model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
            index,
            surface_id,
            u,
            v,
        ))
    };
    let (Some(edge), Some(inner)) = (point(edge)?, point(inner)?) else {
        return Ok(false);
    };
    Ok(super::geometry::points_coincide(
        edge.get(),
        inner.get(),
        resolution,
    ))
}

fn pcurve_excess_is_coincident(
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
    (geometry, range): (&PcurveGeometry, [f64; 2]),
    (bounds, periodic): (Option<[Option<DeclaredInterval>; 4]>, [bool; 2]),
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let (PcurveGeometry::Nurbs { nurbs }, Some(limits)) = (
        geometry,
        bounds.and_then(|bounds| admitted_parameter_limits(bounds, periodic)),
    ) else {
        return Ok(false);
    };
    let Some(spans) = restricted_pcurve_spans(nurbs, range) else {
        return Ok(false);
    };
    // Reject immediately if any span endpoint itself leaves the support
    // boundary by at least the resolution, without spending subdivision work.
    for span in &spans {
        for endpoint in [span.controls.first(), span.controls.last()]
            .into_iter()
            .flatten()
        {
            let Some(pair) = project_pcurve_control(endpoint) else {
                return Ok(false);
            };
            if !pcurve_point_excess_is_coincident(index, surface_id, pair, limits, resolution, ctx)?
            {
                return Ok(false);
            }
        }
    }
    let Some(hull) = refined_pcurve_hull(nurbs, range, limits, HullRefinement::RefineToDepth)
    else {
        return Ok(false);
    };
    for pair in hull {
        if !pcurve_point_excess_is_coincident(index, surface_id, pair, limits, resolution, ctx)? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn periodic_surface_parameters(surface: &SurfaceGeometry) -> [bool; 2] {
    match surface {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) => {
            [surface.u_periodic(), surface.v_periodic()]
        }
        _ => [false, false],
    }
}

pub(super) fn surface_parameter_bounds(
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

fn edge_range_matches_curve(
    ctx: &DecodeContext<'_>,
    edge: &Edge,
    carrier_index: &ModelIndex<'_>,
    points: [Point3; 2],
    tolerance: f64,
) -> Result<bool, cadmpeg_core::decode::ResourceLimit> {
    let geometry = edge
        .curve()
        .and_then(|curve| carrier_index.curves(curve.as_str(), cadmpeg_ir::index::StandardIndex))
        .and_then(|curve| curve.geometry.solved());
    match geometry.zip(edge.param_range()) {
        Some((geometry, range)) => range_ends_at(ctx, geometry, range, points, tolerance),
        None => Ok(false),
    }
}

/// Whether `entry` carries the Entity Use Flag of a Type 142 parameter curve:
/// 05, or 00 for a Type 102 in IGES 4.0, whose Table 3 admits 00 only.
fn parameter_curve_use_flag_valid(entry: &DirectoryEntry, global_table: GlobalTable) -> bool {
    match entry.status.use_flag(global_table) {
        Some(UseFlag::Parametric) => true,
        Some(UseFlag::Geometry) => {
            matches!(global_table, GlobalTable::V4_0) && entry.entity_type == 102
        }
        _ => false,
    }
}

#[derive(Clone, Copy)]
struct BoundaryMatch<'a> {
    surface_id: &'a SurfaceId,
    pcurves: &'a [(PcurveGeometry, [f64; 2])],
    sense: Sense,
    tolerance: f64,
    pcurve_tolerance: f64,
    parameter_curves_authoritative: bool,
    reversal: PairedSegmentReversal,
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
        pcurve_tolerance,
        parameter_curves_authoritative,
        reversal,
    } = boundary;
    let candidates_with_endpoints = resolved.len();
    let mut matched = Vec::<(&Edge, FinitePoint3, FinitePoint3)>::new();
    for (edge, start, end) in resolved {
        let points = [start.get(), end.get()];
        if edge_range_matches_curve(ctx, edge, carrier_index, points, tolerance)
            .map_err(|limit| BoundaryEdgeSelectionError::Resource(limit.into()))?
            && !matched
                .iter()
                .any(|(kept, ..)| kept.param_range() == edge.param_range())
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
            Ok((edge.clone(), start, end, PcurveDirection::Traversal))
        } else {
            Err(BoundaryEdgeSelectionError::Ambiguous)
        };
    }

    let chain = evaluate_pcurve_endpoints(
        carrier_index,
        surface_id,
        pcurves,
        [tolerance, pcurve_tolerance],
        ctx,
    )
    .map_err(BoundaryEdgeSelectionError::Resource)?;
    let mut orders = Vec::with_capacity(candidates.len());
    for &(edge, start, end) in &candidates {
        let Some((first, last)) = chain else {
            orders.push(None);
            continue;
        };
        let misses = EndMisses::new([first.get(), last.get()], [start.get(), end.get()]);
        let Some(order) = misses.within(pcurve_tolerance) else {
            orders.push(None);
            continue;
        };
        let resolved = if order == EndOrder::Either
            && !close(start.get(), end.get(), tolerance)
            && !close(first.get(), last.get(), tolerance)
        {
            let probed = open_pcurve_direction(
                edge,
                carrier_index,
                surface_id,
                pcurves,
                tolerance,
                pcurve_tolerance,
                ctx,
            )
            .map_err(BoundaryEdgeSelectionError::Resource)?;
            match probed.or_else(|| misses.nearer()) {
                Some(Sense::Forward) => EndOrder::Along,
                Some(Sense::Reversed) => EndOrder::Against,
                None => EndOrder::Either,
            }
        } else {
            order
        };
        orders.push(Some(resolved));
    }
    let agreeing_in = |direction: Sense| -> Vec<_> {
        candidates
            .iter()
            .zip(&orders)
            .filter(|&(_, order)| {
                order.is_some_and(|order| order.sense().is_none_or(|sense| sense == direction))
            })
            .map(|(&(edge, start, end), &order)| (edge, start, end, order))
            .collect()
    };
    let mut agreeing = agreeing_in(sense);
    let mut direction = PcurveDirection::Traversal;
    if reversal == PairedSegmentReversal::ReverseModelCurve {
        let opposite = sense.reversed();
        if agreeing.is_empty() {
            agreeing = agreeing_in(opposite);
            direction = PcurveDirection::ReversedModelCurve;
        } else if let [(edge, _, _, Some(EndOrder::Either))] = agreeing.as_slice() {
            if closed_pcurve_direction(edge, carrier_index, surface_id, pcurves, tolerance, ctx)
                .map_err(BoundaryEdgeSelectionError::Resource)?
                == Some(opposite)
            {
                direction = PcurveDirection::ReversedModelCurve;
            }
        }
    } else if sense == Sense::Reversed {
        if agreeing.is_empty() {
            agreeing = agreeing_in(Sense::Forward);
            direction = PcurveDirection::ModelCurve;
        } else if let [(edge, _, _, Some(EndOrder::Either))] = agreeing.as_slice() {
            if closed_pcurve_direction(edge, carrier_index, surface_id, pcurves, tolerance, ctx)
                .map_err(BoundaryEdgeSelectionError::Resource)?
                == Some(Sense::Forward)
            {
                direction = PcurveDirection::ModelCurve;
            }
        }
    } else if reversal == PairedSegmentReversal::ReversePcurve {
        if agreeing.is_empty() {
            agreeing = agreeing_in(Sense::Reversed);
            direction = PcurveDirection::ModelCurve;
        } else if let [(edge, _, _, Some(EndOrder::Either))] = agreeing.as_slice() {
            if closed_pcurve_direction(edge, carrier_index, surface_id, pcurves, tolerance, ctx)
                .map_err(BoundaryEdgeSelectionError::Resource)?
                == Some(Sense::Reversed)
            {
                direction = PcurveDirection::ModelCurve;
            }
        }
    }
    match agreeing.as_slice() {
        [(edge, start, end, _)] => Ok(((*edge).clone(), *start, *end, direction)),
        [] if !parameter_curves_authoritative && candidates.len() == 1 => {
            let (edge, start, end) = candidates[0];
            Ok((edge.clone(), start, end, PcurveDirection::Disagrees))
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
        .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
        .or_else(|| match curve.geometry.solved() {
            Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
                cadmpeg_ir::geometry::nurbs::nurbs_pcurve_parameter_domain(
                    nurbs.degree(),
                    nurbs.knots(),
                    nurbs.pole_count(),
                )
                .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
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
        Edge::new(crate::ids::edge(stem), carrier),
        start,
        end,
    )))
}

fn pcurve_probe_points(
    edge: &Edge,
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
    pcurves: &[(PcurveGeometry, [f64; 2])],
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(cadmpeg_ir::math::Point3, [cadmpeg_ir::math::Point3; 2])>, CodecError> {
    let ([(pcurve, [first, last])], Some(curve), Some(range)) = (
        pcurves,
        edge.curve()
            .and_then(|curve| index.curves(curve.as_str(), cadmpeg_ir::index::StandardIndex)),
        edge.param_range(),
    ) else {
        return Ok(None);
    };
    let [start, end] = range.get();
    let at = |parameter: f64| -> Result<_, CodecError> {
        Ok(finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::curve_point(ctx, &curve.geometry, parameter),
        )?)?
        .map(FinitePoint3::get))
    };
    let step = (end - start) * CLOSED_EDGE_PROBE;
    let inside = first + (last - first) * CLOSED_EDGE_PROBE;
    let (Some(probe), Some(early), Some(late)) = (
        mapped_pcurve_point(index, surface_id, pcurve, inside, resolution, ctx)?,
        at(start + step)?,
        at(end - step)?,
    ) else {
        return Ok(None);
    };
    Ok(Some((probe.get(), [early, late])))
}

/// On a nearly-closed open edge whose pcurve and model curve may run at
/// different parameter speeds (for example joined composite curves), trust
/// the interior probe only when it lands within `pcurve_tolerance` of exactly
/// one of the two reference points.
fn open_pcurve_direction(
    edge: &Edge,
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
    pcurves: &[(PcurveGeometry, [f64; 2])],
    resolution: f64,
    pcurve_tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Sense>, CodecError> {
    let Some((probe, [early, late])) =
        pcurve_probe_points(edge, index, surface_id, pcurves, resolution, ctx)?
    else {
        return Ok(None);
    };
    Ok(EndOrder::of(
        probe.distance(early) <= pcurve_tolerance,
        probe.distance(late) <= pcurve_tolerance,
    )
    .and_then(EndOrder::sense))
}

pub(super) fn closed_pcurve_direction(
    edge: &Edge,
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
    pcurves: &[(PcurveGeometry, [f64; 2])],
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Sense>, CodecError> {
    let Some((probe, ends)) =
        pcurve_probe_points(edge, index, surface_id, pcurves, resolution, ctx)?
    else {
        return Ok(None);
    };
    Ok(sense_from_inside(probe, ends))
}

/// Whether `curve_id` states a boundary of `support` by itself: each of its
/// edges, or its own range where it has none, lies on the support within its
/// fit tolerance and inside the declared parameter `limits`.
fn model_curve_bounds_support(
    curve_id: &CurveId,
    edges_by_curve: &BTreeMap<&CurveId, Vec<&Edge>>,
    support: &winding::TrimmedSupport<'_, '_>,
    limits: [[f64; 2]; 2],
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let Some(curve) = support
        .index
        .curves(curve_id.as_str(), cadmpeg_ir::index::StandardIndex)
    else {
        return Ok(false);
    };
    let mut ranges: Vec<[f64; 2]> = edges_by_curve
        .get(curve_id)
        .into_iter()
        .flatten()
        .filter_map(|edge| edge.param_range())
        .map(cadmpeg_ir::scalar::FiniteVector::get)
        .collect();
    if ranges.is_empty() {
        ranges.extend(
            curve
                .parameter_range
                .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints),
        );
    }
    if ranges.is_empty() {
        return Ok(false);
    }
    for range in ranges {
        let Some(pairs) = winding::model_curve_on_support((&curve.geometry, range), support, ctx)?
        else {
            return Ok(false);
        };
        for pair in pairs {
            if !pcurve_point_excess_is_coincident(
                support.index,
                support.surface_id,
                pair,
                limits,
                support.fit_tolerance,
                ctx,
            )? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The model point of `pcurve` at `parameter`. A pair past the edge of a
/// bounded support by an excess smaller than `resolution` in model space has
/// the point of that edge.
fn mapped_pcurve_point(
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
    pcurve: &PcurveGeometry,
    parameter: f64,
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<FinitePoint3>, CodecError> {
    let Some(uv) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
        cadmpeg_ir::eval::decode::pcurve_uv(ctx, pcurve, parameter),
    )?)?
    else {
        return Ok(None);
    };
    let pair = [uv.u, uv.v];
    let point = |[u, v]: [f64; 2]| {
        finite_or_refusal(cadmpeg_ir::eval::model_surface_point_by_id(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
            index,
            surface_id,
            u,
            v,
        ))
    };
    if let Some(point) = point(pair)? {
        return Ok(Some(point));
    }
    let Some(limits) = support_evaluation_domain(index, surface_id, ctx)? else {
        return Ok(None);
    };
    let edge = clamped(pair, limits);
    if edge == pair
        || !pcurve_point_excess_is_coincident(index, surface_id, pair, limits, resolution, ctx)?
    {
        return Ok(None);
    }
    Ok(point(edge)?)
}

/// The parameter domain that `model_surface_point_by_id` evaluates on
/// `surface_id`: procedural bounds take precedence over any cached solved
/// carrier because `model_surface_point_by_id` dispatches to the procedural
/// definition when one is attached.
fn support_evaluation_domain(
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
    ctx: &DecodeContext<'_>,
) -> Result<Option<[[f64; 2]; 2]>, CodecError> {
    if index
        .procedural_surface_for_surface(surface_id.as_str(), cadmpeg_ir::index::StandardIndex)
        .is_some_and(|procedural| {
            !matches!(
                procedural.definition(),
                ProceduralSurfaceDefinition::Exact(_)
            )
        })
    {
        let Some(bounds) = surface_parameter_bounds(index, surface_id, ctx)? else {
            return Ok(None);
        };
        let interval = |low: Option<f64>, high: Option<f64>| {
            [low, high]
                .into_iter()
                .flatten()
                .all(f64::is_finite)
                .then(|| {
                    [
                        low.unwrap_or(f64::NEG_INFINITY),
                        high.unwrap_or(f64::INFINITY),
                    ]
                })
        };
        return Ok(interval(bounds[0], bounds[1])
            .zip(interval(bounds[2], bounds[3]))
            .map(|(u, v)| [u, v]));
    }
    Ok(nurbs_support_domain(index, surface_id))
}

/// The knot domain of `nurbs` on each axis.
pub(super) fn knot_domains(nurbs: &NurbsSurface) -> [Option<[f64; 2]>; 2] {
    [
        cadmpeg_ir::geometry::nurbs::nurbs_domain_knots(
            nurbs.u_degree(),
            nurbs.u_knots(),
            nurbs.u_count(),
        ),
        cadmpeg_ir::geometry::nurbs::nurbs_domain_knots(
            nurbs.v_degree(),
            nurbs.v_knots(),
            nurbs.v_count(),
        ),
    ]
}

/// The knot domain of the NURBS surface `surface_id` on its two axes.
pub(super) fn nurbs_support_domain(
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
) -> Option<[[f64; 2]; 2]> {
    let surface = index.surfaces(surface_id.as_str(), cadmpeg_ir::index::StandardIndex)?;
    let SolvedSurfaceGeometry::Nurbs(nurbs) = surface.geometry.solved()? else {
        return None;
    };
    let [u, v] = knot_domains(nurbs);
    Some([u?, v?])
}

pub(super) fn mapped_pcurve_ends(
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
    (pcurve, [start, end]): &(PcurveGeometry, [f64; 2]),
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(FinitePoint3, FinitePoint3)>, CodecError> {
    let Some(start) = mapped_pcurve_point(index, surface_id, pcurve, *start, resolution, ctx)?
    else {
        return Ok(None);
    };
    Ok(
        mapped_pcurve_point(index, surface_id, pcurve, *end, resolution, ctx)?
            .map(|end| (start, end)),
    )
}

pub(super) fn chain_ends(
    mapped: &[(FinitePoint3, FinitePoint3)],
    tolerance: f64,
) -> Option<(FinitePoint3, FinitePoint3)> {
    let (first, last) = (mapped.first()?.0, mapped.last()?.1);
    let images = mapped
        .iter()
        .map(|(start, end)| [start.get(), end.get()])
        .collect::<Vec<_>>();
    chain_follows(&images, [first.get(), last.get()], |_, left, right| {
        close(left, right, tolerance)
    })
    .then_some((first, last))
}

fn evaluate_pcurve_endpoints(
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
    pcurves: &[(PcurveGeometry, [f64; 2])],
    [resolution, tolerance]: [f64; 2],
    ctx: &DecodeContext<'_>,
) -> Result<Option<(FinitePoint3, FinitePoint3)>, CodecError> {
    let mut mapped = Vec::with_capacity(pcurves.len());
    for pcurve in pcurves {
        let Some(ends) = mapped_pcurve_ends(index, surface_id, pcurve, resolution, ctx)? else {
            return Ok(None);
        };
        mapped.push(ends);
    }
    Ok(chain_ends(&mapped, tolerance))
}

enum SupportJoin {
    Forward { closed: bool },
    Reversed { senses: Vec<Sense>, closed: bool },
    Disjoined,
}

/// Whether the pieces of the parameter curve `curve` join end to start on the
/// surface `support` within the Global minimum resolution, either as stated or
/// after reversing a subset of the direct composite children.
fn pcurve_joins_on_support(
    curve: u32,
    support: u32,
    carrier_index: &ModelIndex<'_>,
    composite_index: &CompositeIndex,
    global: &ProjectedGlobal,
    ctx: &DecodeContext<'_>,
) -> Result<SupportJoin, CodecError> {
    let resolution = global.minimum_resolution_mm();
    let surface_id = crate::ids::surface(&crate::ids::Stem::directory(support));
    let Some(surface) =
        carrier_index.surfaces(surface_id.as_str(), cadmpeg_ir::index::StandardIndex)
    else {
        return Ok(SupportJoin::Disjoined);
    };
    let support_ref = PcurveSupport {
        surface_id: &surface_id,
        geometry: &surface.geometry,
        factor: global.length_factor_mm(),
    };
    let curve_id = crate::ids::curve(&crate::ids::Stem::directory(curve));
    let pieces = PcurveCollection {
        index: carrier_index,
        support: &support_ref,
        tolerance: Some(resolution),
        ctx,
        composite_index: Some(composite_index),
        collected: BTreeMap::new(),
    }
    .collect(&curve_id, 0);
    if let Ok(Some(pieces)) = pieces {
        let pcurves: Vec<_> = pieces.into_iter().map(|(pcurve, _)| pcurve).collect();
        if let Some((first, last)) =
            evaluate_pcurve_endpoints(carrier_index, &surface_id, &pcurves, [resolution; 2], ctx)?
        {
            return Ok(SupportJoin::Forward {
                closed: close(first.get(), last.get(), resolution),
            });
        }
    } else if let Err(error) = pieces {
        error.non_resource()?;
        return Ok(SupportJoin::Disjoined);
    }
    let Some(SolvedCurveGeometry::Composite { segments, .. }) = carrier_index
        .curves(curve_id.as_str(), cadmpeg_ir::index::StandardIndex)
        .and_then(|curve| curve.geometry.solved())
    else {
        return Ok(SupportJoin::Disjoined);
    };
    if segments.len() < 2 || segments.iter().any(|segment| !segment.same_sense) {
        return Ok(SupportJoin::Disjoined);
    }
    let mut mapped = Vec::with_capacity(segments.len());
    for segment in segments {
        let piece = match pcurve_geometry_for_curve_id(
            carrier_index,
            &segment.curve,
            &support_ref,
            Some(resolution),
            ctx,
            Some(composite_index),
        ) {
            Ok(Some(piece)) => piece,
            Ok(None) => return Ok(SupportJoin::Disjoined),
            Err(error) => {
                error.non_resource()?;
                return Ok(SupportJoin::Disjoined);
            }
        };
        let Some(ends) = mapped_pcurve_ends(carrier_index, &surface_id, &piece, resolution, ctx)?
        else {
            return Ok(SupportJoin::Disjoined);
        };
        mapped.push(ends);
    }
    let Some(senses) = super::composite::joining_senses(&mapped, resolution) else {
        return Ok(SupportJoin::Disjoined);
    };
    let (Some(&(first_start, first_end)), Some(&(last_start, last_end))) =
        (mapped.first(), mapped.last())
    else {
        return Ok(SupportJoin::Disjoined);
    };
    let first = match senses.first().copied() {
        Some(Sense::Forward) => first_start,
        Some(Sense::Reversed) => first_end,
        None => return Ok(SupportJoin::Disjoined),
    };
    let last = match senses.last().copied() {
        Some(Sense::Forward) => last_end,
        Some(Sense::Reversed) => last_start,
        None => return Ok(SupportJoin::Disjoined),
    };
    let closed = close(first.get(), last.get(), resolution);
    if senses.contains(&Sense::Reversed) {
        Ok(SupportJoin::Reversed { senses, closed })
    } else {
        Ok(SupportJoin::Forward { closed })
    }
}

/// The largest distance that a chain of parameter curves shows between its
/// own pieces and from the two ends of its edge, in the nearer direction.
fn pcurve_chain_gap(
    index: &ModelIndex<'_>,
    surface_id: &SurfaceId,
    pcurves: &[(PcurveGeometry, [f64; 2])],
    ends: [FinitePoint3; 2],
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<f64, CodecError> {
    let mut mapped = Vec::with_capacity(pcurves.len());
    for pcurve in pcurves {
        let Some(ends) = mapped_pcurve_ends(index, surface_id, pcurve, resolution, ctx)? else {
            return Ok(0.0);
        };
        mapped.push(ends);
    }
    let (Some((first, _)), Some((_, last))) = (mapped.first(), mapped.last()) else {
        return Ok(0.0);
    };
    let misses = EndMisses::new([first.get(), last.get()], ends.map(FinitePoint3::get));
    Ok(mapped
        .windows(2)
        .map(|pair| pair[0].1.get().distance(pair[1].0.get()))
        .fold(misses.along.min(misses.against), f64::max))
}

/// The diagonal of the box around the model curves of a boundary, from points
/// at equal steps of each curve range.
fn boundary_extent(
    segments: &[ResolvedBoundarySegment],
    carrier_index: &ModelIndex<'_>,
    edges_by_curve: &BTreeMap<&CurveId, Vec<&Edge>>,
    ctx: &DecodeContext<'_>,
) -> Result<f64, CodecError> {
    let mut pending: Vec<&CurveId> = segments
        .iter()
        .filter_map(|segment| segment.model_curve.as_ref())
        .collect();
    let mut seen = BTreeSet::new();
    let mut points = Vec::new();
    while let Some(curve_id) = pending.pop() {
        if !seen.insert(curve_id) {
            continue;
        }
        let Some(geometry) = carrier_index
            .curves(curve_id.as_str(), cadmpeg_ir::index::StandardIndex)
            .and_then(|curve| curve.geometry.solved())
        else {
            continue;
        };
        if let SolvedCurveGeometry::Composite { segments, .. } = geometry {
            pending.extend(segments.iter().map(|segment| &segment.curve));
            continue;
        }
        let ranges = edges_by_curve
            .get(curve_id)
            .into_iter()
            .flatten()
            .filter_map(|edge| edge.param_range());
        for range in ranges {
            let [start, end] = range.get();
            for step in 0..=BOUNDARY_EXTENT_STEPS {
                let parameter =
                    start + (end - start) * f64::from(step) / f64::from(BOUNDARY_EXTENT_STEPS);
                let Some(point) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::curve_point(ctx, geometry, parameter),
                )?)?
                else {
                    continue;
                };
                points.push(point.get());
            }
        }
    }
    Ok(winding::points_extent(&points).unwrap_or(0.0))
}

fn type102_child_curve_ids(
    sequence: u32,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    carrier_index: &ModelIndex<'_>,
) -> Option<Vec<CurveId>> {
    let entry = entries.get(sequence).copied()?;
    if entry.entity_type != 102 || entry.form != 0 {
        return None;
    }
    let record = records.get(&sequence).copied()?;
    let count = record.count(1).filter(|count| *count > 0)?;
    let mut children = Vec::with_capacity(count);
    for offset in 0..count {
        let child_sequence = offset
            .checked_add(2)
            .and_then(|index| pointer(record, index))?;
        let child_id = crate::ids::curve(&crate::ids::Stem::directory(child_sequence));
        carrier_index.curves(child_id.as_str(), cadmpeg_ir::index::StandardIndex)?;
        children.push(child_id);
    }
    Some(children)
}

/// Adds one segment for each child of a boundary segment, in the order in which
/// the segment runs through them. A child is its sense, its model curve and its
/// parameter curve.
fn push_child_segments(
    expanded: &mut Vec<ResolvedBoundarySegment>,
    segment: &BoundarySegment,
    children: impl Iterator<Item = (Sense, CurveId, Option<CurveId>)>,
    preference: Preference,
    reversal: PairedSegmentReversal,
) {
    let start = expanded.len();
    expanded.extend(
        children.map(|(sense, model_curve, pcurve)| ResolvedBoundarySegment {
            model_curve: Some(model_curve),
            pcurves: pcurve.into_iter().collect(),
            sense,
            preference,
            reversal,
            dropped_alternate_pcurve: DroppedAlternatePcurve::None,
        }),
    );
    if segment.sense == Sense::Reversed {
        expanded[start..].reverse();
    }
}

fn expand_degraded_boundary_segments(
    segments: &[BoundarySegment],
    agreement: BoundaryAgreement,
    carrier_index: &ModelIndex<'_>,
    edges_by_curve: &BTreeMap<&CurveId, Vec<&Edge>>,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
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
            let degraded_pcurve_children = if pcurve_ids.len() == 1 {
                match carrier_index
                    .curves(pcurve_ids[0].as_str(), cadmpeg_ir::index::StandardIndex)
                    .and_then(|curve| curve.geometry.solved())
                {
                    Some(SolvedCurveGeometry::Composite {
                        segments: pc_segs, ..
                    }) if !pc_segs.is_empty() => Some(pc_segs),
                    _ => None,
                }
            } else {
                None
            };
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
                    if !mc_children.is_empty() {
                        let sense_of = |child: &cadmpeg_ir::geometry::CompositeCurveSegment| {
                            if child.same_sense {
                                segment.sense
                            } else {
                                segment.sense.reversed()
                            }
                        };
                        if let Some(pc_segs) = degraded_pcurve_children
                            .filter(|pc_segs| pc_segs.len() == mc_children.len())
                        {
                            push_child_segments(
                                &mut expanded,
                                segment,
                                mc_children.iter().zip(pc_segs).map(|(mc, pc)| {
                                    (sense_of(mc), mc.curve.clone(), Some(pc.curve.clone()))
                                }),
                                segment.preference,
                                PairedSegmentReversal::ReversePcurve,
                            );
                            continue;
                        }
                        let paired = match agreement {
                            BoundaryAgreement::Resolution => {
                                segment.preference == Preference::Either
                            }
                            BoundaryAgreement::Measured => {
                                segment.preference.needs_parameter_curves()
                            }
                        };
                        if paired
                            && segment.pcurves.len() == 1
                            && entries
                                .get(segment.pcurves[0])
                                .is_some_and(|entry| entry.transform == 0)
                        {
                            if let Some(pc_children) = type102_child_curve_ids(
                                segment.pcurves[0],
                                entries,
                                records,
                                carrier_index,
                            )
                            .filter(|pc_children| pc_children.len() == mc_children.len())
                            {
                                push_child_segments(
                                    &mut expanded,
                                    segment,
                                    mc_children
                                        .iter()
                                        .zip(pc_children)
                                        .map(|(mc, pc)| (sense_of(mc), mc.curve.clone(), Some(pc))),
                                    segment.preference,
                                    PairedSegmentReversal::ReverseModelCurve,
                                );
                                continue;
                            }
                        }
                        if pcurve_ids.is_empty() || !segment.preference.needs_parameter_curves() {
                            let start = expanded.len();
                            push_child_segments(
                                &mut expanded,
                                segment,
                                mc_children
                                    .iter()
                                    .map(|mc| (sense_of(mc), mc.curve.clone(), None)),
                                Preference::ModelCurve,
                                PairedSegmentReversal::None,
                            );
                            if !pcurve_ids.is_empty() {
                                let unreadable = pcurve_ids.iter().any(|pcurve_id| {
                                    carrier_index
                                        .curves(
                                            pcurve_id.as_str(),
                                            cadmpeg_ir::index::StandardIndex,
                                        )
                                        .and_then(|curve| curve.geometry.solved())
                                        .is_none()
                                });
                                if let Some(first) = expanded.get_mut(start) {
                                    first.dropped_alternate_pcurve = if unreadable {
                                        DroppedAlternatePcurve::Unreadable
                                    } else {
                                        DroppedAlternatePcurve::UnpairedComposite
                                    };
                                }
                            }
                            continue;
                        }
                    }
                }
            } else if let (Some(mc_sequence), Some(pc_segs)) =
                (segment.model_curve, degraded_pcurve_children)
            {
                if let Some(mc_children) =
                    type102_child_curve_ids(mc_sequence, entries, records, carrier_index)
                        .filter(|mc_children| mc_children.len() == pc_segs.len())
                {
                    push_child_segments(
                        &mut expanded,
                        segment,
                        mc_children
                            .into_iter()
                            .zip(pc_segs)
                            .map(|(mc, pc)| (segment.sense, mc, Some(pc.curve.clone()))),
                        segment.preference,
                        PairedSegmentReversal::ReversePcurve,
                    );
                    continue;
                }
            }
        }
        expanded.push(ResolvedBoundarySegment {
            model_curve: model_curve_id,
            pcurves: pcurve_ids,
            sense: segment.sense,
            preference: segment.preference,
            reversal: PairedSegmentReversal::None,
            dropped_alternate_pcurve: DroppedAlternatePcurve::None,
        });
    }
    expanded
}

const TRIMMED_PARALLEL_THRESHOLD: usize = 32;
const TRIMMED_CHUNK: usize = 16;

struct TrimmingReadContext<'a, 'idx, 'entry> {
    ir: &'a CadIr,
    entries: &'idx crate::directory::SeqIndex<&'entry DirectoryEntry>,
    records: &'idx BTreeMap<u32, &'entry ParameterRecord>,
    global: &'idx ProjectedGlobal,
    limits: super::geometry::ProjectionLimits,
    carrier_index: &'idx ModelIndex<'a>,
    edges_by_curve: &'idx BTreeMap<&'a CurveId, Vec<&'a Edge>>,
    boundaries: &'idx BTreeMap<u32, BoundaryDefinition>,
    owner_definition_by_entity: &'idx BTreeMap<u32, u32>,
    composite_index: &'idx std::sync::OnceLock<CompositeIndex>,
}

impl TrimmingReadContext<'_, '_, '_> {
    /// The segments of `boundary` and the distance up to which they agree.
    fn boundary_segments(
        &self,
        boundary: &BoundaryDefinition,
        agreement: BoundaryAgreement,
        ctx: &DecodeContext<'_>,
    ) -> Result<(Vec<ResolvedBoundarySegment>, f64), CodecError> {
        let segments = expand_degraded_boundary_segments(
            &boundary.segments,
            agreement,
            self.carrier_index,
            self.edges_by_curve,
            self.entries,
            self.records,
        );
        let resolution = self.global.minimum_resolution_mm();
        let tolerance = match agreement {
            BoundaryAgreement::Resolution => resolution,
            BoundaryAgreement::Measured => resolution.max(
                BOUNDARY_GAP_FRACTION
                    * boundary_extent(&segments, self.carrier_index, self.edges_by_curve, ctx)?,
            ),
        };
        Ok((segments, tolerance))
    }
}

struct TrimmedEntryOutcome<'entry> {
    losses: Vec<LossNote>,
    recorded_points: Vec<(PointId, crate::ids::Stem)>,
    recorded_surface: Option<(SurfaceId, u32)>,
    staged: Option<sewing::StagedTrimmedFace<'entry>>,
}

/// Reads one face at the Global minimum resolution. Where curves of a boundary
/// lie farther apart, the face is read again with the distance that they show,
/// and the first reading holds if the second gives no face.
fn stage_trimmed_entry<'entry>(
    entry: &'entry DirectoryEntry,
    shared_ctx: &TrimmingReadContext<'_, '_, 'entry>,
    shared_pcurves: &mut SharedPcurves,
    planar_budget: &cadmpeg_core::decode::WorkBudget,
    ctx: &DecodeContext<'_>,
) -> Result<TrimmedEntryOutcome<'entry>, CodecError> {
    let mut read = |agreement| {
        let mut reading = BoundaryReading {
            agreement,
            curves_apart: false,
        };
        let outcome = stage_trimmed_entry_reading(
            entry,
            shared_ctx,
            shared_pcurves,
            planar_budget,
            &mut reading,
            ctx,
        )?;
        Ok::<_, CodecError>((outcome, reading.curves_apart))
    };
    let (stated, curves_apart) = read(BoundaryAgreement::Resolution)?;
    if curves_apart {
        let (measured, still_apart) = read(BoundaryAgreement::Measured)?;
        if measured.staged.is_some() && !still_apart {
            return Ok(measured);
        }
    }
    Ok(stated)
}

fn stage_trimmed_entry_reading<'entry>(
    entry: &'entry DirectoryEntry,
    shared_ctx: &TrimmingReadContext<'_, '_, 'entry>,
    shared_pcurves: &mut SharedPcurves,
    planar_budget: &cadmpeg_core::decode::WorkBudget,
    reading: &mut BoundaryReading,
    ctx: &DecodeContext<'_>,
) -> Result<TrimmedEntryOutcome<'entry>, CodecError> {
    let mut losses = Vec::new();
    let mut recorded_points = Vec::new();
    let mut recorded_surface = None;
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
    let Some(record) = super::require_geometry_record(records, entry, &mut losses) else {
        return Ok(TrimmedEntryOutcome {
            losses,
            recorded_points,
            recorded_surface,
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
        mut dropped_inner,
        mut valid,
    ) = if surface_kind == BoundarySurfaceKind::Trimmed {
        let Some(surface) = pointer(record, TRIMMED_SUPPORT) else {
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
                staged: None,
            });
        };
        let Some(inner_count) = record.count(TRIMMED_INNER_COUNT) else {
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
                staged: None,
            });
        };
        let mut sequences = Vec::new();
        let mut explicit_outer_sequence = None;
        if has_explicit_outer {
            let Some(outer) = pointer(record, TRIMMED_OUTER_BOUNDARY) else {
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
                    staged: None,
                });
            };
            if entries
                .get(outer)
                .is_none_or(|target| target.entity_type != 142 || target.form != 0)
            {
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    (!entries.contains_key(outer)).then_some(outer),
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
                staged: None,
            });
        }
        let mut dropped_inner = false;
        let valid = true;
        for index in 0..inner_count {
            let Some(sequence) = TRIMMED_INNER_BOUNDARIES
                .checked_add(index)
                .and_then(|field| pointer(record, field))
            else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Unreadable,
                    format_args!("trimmed-surface inner-boundary pointer is invalid"),
                );
                dropped_inner = true;
                continue;
            };
            if entries
                .get(sequence)
                .is_none_or(|target| target.entity_type != 142 || target.form != 0)
            {
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    (!entries.contains_key(sequence)).then_some(sequence),
                    Cause::Unreadable,
                    format_args!(
                        "trimmed-surface inner-boundary pointer does not target a Type 142 \
                     Form 0 entity"
                    ),
                );
                dropped_inner = true;
                continue;
            }
            sequences.push(sequence);
        }
        (
            surface,
            sequences,
            has_explicit_outer,
            explicit_outer_sequence,
            dropped_inner,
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
                staged: None,
            });
        };
        let Some(surface) = pointer(record, BOUNDED_SUPPORT) else {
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
                staged: None,
            });
        };
        let Some(count) = record.count(BOUNDED_COUNT).filter(|count| *count > 0) else {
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
                staged: None,
            });
        };
        let mut sequences = Vec::new();
        let mut valid = true;
        for index in 0..count {
            let Some(sequence) = BOUNDED_BOUNDARIES
                .checked_add(index)
                .and_then(|field| pointer(record, field))
            else {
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
                .get(sequence)
                .is_none_or(|target| target.entity_type != 141 || target.form != 0)
            {
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    (!entries.contains_key(sequence)).then_some(sequence),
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
        (surface, sequences, false, None, false, valid)
    };
    if !valid {
        return Ok(TrimmedEntryOutcome {
            losses,
            recorded_points,
            recorded_surface,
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
    let support_parameter_limits = support_parameter_intervals
        .and_then(|bounds| admitted_parameter_limits(bounds, periodic_parameters));
    let stated_parameters = support_parameter_bounds.map_or([None, None], |bounds| {
        [[0, 1], [2, 3]]
            .map(|[low, high]| bounds[low].zip(bounds[high]).map(|(low, high)| [low, high]))
    });
    let implicit_outer_domain = surface_kind == BoundarySurfaceKind::Trimmed
        && !has_explicit_outer
        && !boundary_sequences.is_empty();
    let mut implicit_boundary_curves = Vec::new();
    let mut implicit_boundary_pcurves = Vec::new();
    let mut loop_ids = Vec::new();
    let mut explicit_outer_loop: Option<cadmpeg_ir::ids::LoopId> = None;
    let mut linear_boundary_candidates = Vec::new();
    let mut face_tolerance: f64;
    let mut widest_gap: f64;
    let base_losses_len = losses.len();
    let base_dependencies_len = face_dependencies.len();
    let base_curves_apart = reading.curves_apart;
    let base_dropped_inner = dropped_inner;
    let mut arc_angle_shift: Option<PcurveRemap> = None;
    let mut drafts = Vec::new();
    loop {
        losses.truncate(base_losses_len);
        face_dependencies.truncate(base_dependencies_len);
        reading.curves_apart = base_curves_apart;
        dropped_inner = base_dropped_inner;
        implicit_boundary_curves.clear();
        implicit_boundary_pcurves.clear();
        loop_ids.clear();
        linear_boundary_candidates.clear();
        drafts.clear();
        face_tolerance = 0.0;
        widest_gap = 0.0;
        valid = true;
        let mut retry_shift = None;
        for (boundary_index, sequence) in boundary_sequences.iter().copied().enumerate() {
            let is_inner = surface_kind == BoundarySurfaceKind::Trimmed
                && explicit_outer_sequence != Some(sequence);
            let b_deps_len = face_dependencies.len();
            let b_curves_apart = reading.curves_apart;
            let mut boundary_valid = true;
            let Some(boundary) = boundaries.get(&sequence) else {
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    Some(sequence),
                    Cause::Undecoded,
                    format_args!("trimmed-surface boundary definition is missing"),
                );
                if is_inner {
                    dropped_inner = true;
                    continue;
                }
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
                if is_inner {
                    dropped_inner = true;
                    continue;
                }
                valid = false;
                break;
            }
            let (expanded_segments, boundary_tolerance) =
                shared_ctx.boundary_segments(boundary, reading.agreement, ctx)?;
            let mut boundary_gap = 0.0_f64;
            for raw_seg in &boundary.segments {
                if let Some(mc) = raw_seg.model_curve {
                    face_dependencies.push(mc);
                }
                face_dependencies.extend(raw_seg.pcurves.iter().copied());
            }
            let mut items = Vec::new();
            for (resolved_index, segment) in expanded_segments.into_iter().enumerate() {
                if let Some(mc_id) = &segment.model_curve {
                    if let Some(seq) = native_sequence_from_id(mc_id.as_str(), "iges:model:curve#D")
                    {
                        face_dependencies.push(seq);
                    }
                }
                for pc_id in &segment.pcurves {
                    if let Some(seq) = native_sequence_from_id(pc_id.as_str(), "iges:model:curve#D")
                    {
                        face_dependencies.push(seq);
                    }
                }
                let mut pcurves = Some(Vec::new());
                let mut pcurve_curve_ids = Vec::new();
                let mut pcurve_refusal = None;
                let mut missing_pcurve = None;
                for pcurve_id in &segment.pcurves {
                    let resolved = shared_pcurves.resolve(
                        shared_ctx,
                        &PcurveSupport {
                            surface_id: &surface_id,
                            geometry: &support_geometry,
                            factor,
                        },
                        (pcurve_id, surface_sequence),
                        ctx,
                    )?;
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
                                missing_pcurve = native_sequence_from_id(
                                    pcurve_id.as_str(),
                                    "iges:model:curve#D",
                                );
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
                    boundary_valid = false;
                    break;
                }
                match segment.dropped_alternate_pcurve {
                    DroppedAlternatePcurve::None => {}
                    DroppedAlternatePcurve::Unreadable => {
                        super::push_attributed_loss(
                            &mut losses,
                            entry,
                            IgesLossCode::GeometryNotProjected,
                            format_args!(
                                "alternate boundary parameter curve has no readable NURBS carrier; \
                                 model-space curve retained"
                            ),
                        );
                    }
                    DroppedAlternatePcurve::UnpairedComposite => {
                        super::push_attributed_loss(
                            &mut losses,
                            entry,
                            IgesLossCode::GeometryNotProjected,
                            format_args!(
                                "alternate boundary parameter curve dropped while expanding \
                                 composite model-space curve; model-space curve retained"
                            ),
                        );
                    }
                }
                let mut pcurves = match pcurves {
                    Some(pcurves) => pcurves,
                    None if segment.preference.needs_parameter_curves() => {
                        super::push_geometry_loss_needing(
                            &mut losses,
                            entry,
                            missing_pcurve,
                            Cause::Undecoded,
                            format_args!("boundary parameter curve has no NURBS carrier"),
                        );
                        boundary_valid = false;
                        break;
                    }
                    None => {
                        super::push_attributed_loss(
                            &mut losses,
                            entry,
                            IgesLossCode::GeometryNotProjected,
                            format_args!(
                                "alternate boundary parameter curve has no readable NURBS carrier; \
                                 model-space curve retained"
                            ),
                        );
                        Vec::new()
                    }
                };
                let mut parameter_curves_authoritative =
                    segment.preference.needs_parameter_curves();
                if let Some(remap) = arc_angle_shift {
                    for (geometry, _) in &mut pcurves {
                        if let Some(shifted) = remap_pcurve(geometry, remap) {
                            *geometry = shifted;
                        } else {
                            super::push_geometry_loss(
                                &mut losses,
                                entry,
                                Cause::Undecoded,
                                format_args!("shifted boundary parameter curve is not finite"),
                            );
                            boundary_valid = false;
                            break;
                        }
                    }
                    if !boundary_valid {
                        break;
                    }
                }
                let mut pcurve_outside_support = false;
                let mut pcurve_unchecked = false;
                for ((geometry, range), pcurve_curve_id) in pcurves.iter().zip(&pcurve_curve_ids) {
                    let bounds = if arc_angle_shift.is_some() {
                        pcurve_bounds_on_support(
                            carrier_index,
                            &surface_id,
                            (geometry, *range),
                            (support_parameter_intervals, periodic_parameters),
                            carrier_agreement_tolerance,
                            ctx,
                        )?
                    } else {
                        match shared_pcurves
                            .bounds
                            .entry((pcurve_curve_id.clone(), surface_sequence))
                        {
                            Entry::Occupied(bounds) => *bounds.get(),
                            Entry::Vacant(slot) => {
                                let bounds = pcurve_bounds_on_support_with_source(
                                    carrier_index,
                                    &PcurveSupport {
                                        surface_id: &surface_id,
                                        geometry: &support_geometry,
                                        factor,
                                    },
                                    pcurve_curve_id,
                                    (geometry, *range),
                                    (
                                        support_parameter_intervals,
                                        periodic_parameters,
                                        carrier_agreement_tolerance,
                                    ),
                                    &PcurveSource {
                                        entries,
                                        records,
                                        precision: global.real_precision(),
                                    },
                                    ctx,
                                )?;
                                *slot.insert(bounds)
                            }
                        }
                    };
                    if bounds != PcurveBounds::Within {
                        pcurve_unchecked = bounds == PcurveBounds::Unchecked;
                        pcurve_outside_support = !pcurve_unchecked;
                        break;
                    }
                }
                if pcurve_outside_support && arc_angle_shift.is_none() {
                    if let Some(shift) = (ArcShiftSearch {
                        shared_ctx,
                        shared_pcurves,
                        stem: &stem,
                        surface_sequence,
                        surface_id: &surface_id,
                        support_geometry: &support_geometry,
                        support_parameter_intervals,
                        periodic_parameters,
                        boundary_sequences: &boundary_sequences,
                        reading_agreement: reading.agreement,
                        carrier_agreement_tolerance,
                        factor,
                    })
                    .find_unique(ctx)?
                    {
                        retry_shift = Some(shift);
                        break;
                    }
                }
                if pcurve_unchecked {
                    if segment.preference.needs_parameter_curves() {
                        super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("checking the boundary parameter curve against the support parameter bounds exceeds MAX_BEZIER_BLENDS"),
                );
                        boundary_valid = false;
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
                    let model_curve_bounds = match (&segment.model_curve, support_parameter_limits)
                    {
                        (Some(_), _) if !parameter_curves_authoritative => true,
                        (Some(curve_id), Some(limits)) => model_curve_bounds_support(
                            curve_id,
                            edges_by_curve,
                            &winding::TrimmedSupport {
                                index: carrier_index,
                                surface_id: &surface_id,
                                geometry: &support_geometry,
                                stated: stated_parameters,
                                resolution: carrier_agreement_tolerance,
                                fit_tolerance: carrier_agreement_tolerance,
                            },
                            limits,
                            ctx,
                        )?,
                        _ => false,
                    };
                    if !model_curve_bounds {
                        super::give_up(
                            &mut losses,
                            entry,
                            Cause::Undecoded,
                            super::attributed_note(
                                entry,
                                IgesLossCode::BoundaryPcurveOutsideSupportDomain,
                                format_args!(
                                    "IGES entity type {} form {}: boundary parameter curve leaves the \
                             declared support parameter bounds",
                                    entry.entity_type, entry.form
                                ),
                            ),
                        );
                        boundary_valid = false;
                        break;
                    }
                    super::push_attributed_loss(
                        &mut losses,
                        entry,
                        IgesLossCode::BoundaryPcurveOutsideSupportDomain,
                        format_args!(
                            concat!(
                                "IGES entity type {} form {}: boundary parameter curve leaves the ",
                                "declared support parameter bounds; model-space curve retained",
                            ),
                            entry.entity_type, entry.form,
                        ),
                    );
                    pcurves.clear();
                    parameter_curves_authoritative = false;
                }
                let mut model_curve = segment.model_curve;
                let mut selected = None;
                let mut composed = None;
                if let Some(model_curve_id) = &model_curve {
                    let boundary = BoundaryMatch {
                        surface_id: &surface_id,
                        pcurves: &pcurves,
                        sense: segment.sense,
                        tolerance: carrier_agreement_tolerance,
                        pcurve_tolerance: boundary_tolerance,
                        parameter_curves_authoritative,
                        reversal: segment.reversal,
                    };
                    let selection = if let Some(candidates) = edges_by_curve.get(model_curve_id) {
                        select_boundary_edge(candidates, carrier_index, boundary, ctx)
                    } else if let Some((edge, start, end)) = synthesize_bounded_edge_for_curve(
                        carrier_index,
                        model_curve_id,
                        &stem.slot(boundary_index).slot(resolved_index),
                        ctx,
                    )? {
                        select_boundary_edge_from_resolved(
                            vec![(&edge, start, end)],
                            carrier_index,
                            boundary,
                            ctx,
                        )
                    } else {
                        Err(BoundaryEdgeSelectionError::NoBoundedEdge)
                    };
                    match selection {
                        Ok(edge) => selected = Some(edge),
                        Err(error) => {
                            reading.curves_apart |= matches!(
                                error,
                                BoundaryEdgeSelectionError::InvalidRange
                                    | BoundaryEdgeSelectionError::PcurveDisagreement
                            );
                            // A SENSE=2 collection can run in either direction, and
                            // only its model-space curve tells which one.
                            let composition_selected = segment.preference
                                == Preference::ParameterCurves
                                && segment.sense == Sense::Forward
                                && !matches!(error, BoundaryEdgeSelectionError::Ambiguous);
                            let needs = matches!(error, BoundaryEdgeSelectionError::NoBoundedEdge)
                                .then(|| {
                                    native_sequence_from_id(
                                        model_curve_id.as_str(),
                                        "iges:model:curve#D",
                                    )
                                })
                                .flatten();
                            let reason = error.non_resource()?;
                            if composition_selected {
                                composed = evaluate_pcurve_endpoints(
                                    carrier_index,
                                    &surface_id,
                                    &pcurves,
                                    [carrier_agreement_tolerance, boundary_tolerance],
                                    ctx,
                                )?;
                            }
                            if composed.is_none() {
                                super::push_geometry_loss_needing(
                                    &mut losses,
                                    entry,
                                    needs,
                                    Cause::Undecoded,
                                    format_args!("{reason}"),
                                );
                                boundary_valid = false;
                                break;
                            }
                            super::push_attributed_loss(
                                &mut losses,
                                entry,
                                IgesLossCode::BoundaryPcurveDisagrees,
                                format_args!(
                                    "IGES entity type {} form {}: {reason}; preferred boundary \
                                 parameter curve retained without the model-space curve",
                                    entry.entity_type, entry.form,
                                ),
                            );
                        }
                    }
                } else {
                    composed = evaluate_pcurve_endpoints(
                        carrier_index,
                        &surface_id,
                        &pcurves,
                        [carrier_agreement_tolerance, boundary_tolerance],
                        ctx,
                    )?;
                    reading.curves_apart |= composed.is_none();
                }
                let (source_edge, start, end, pcurve_direction) = if let Some(selected) = selected {
                    selected
                } else if let Some((start, end)) = composed {
                    model_curve = None;
                    (
                        Edge::new(
                            crate::ids::edge(&stem.slot(boundary_index).slot(resolved_index)),
                            cadmpeg_ir::topology::EdgeCarrier::Free,
                        ),
                        start,
                        end,
                        PcurveDirection::Traversal,
                    )
                } else {
                    super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!(
                        "boundary parameter curve endpoints could not be evaluated on support surface"
                    ),
                );
                    boundary_valid = false;
                    break;
                };
                if pcurve_direction == PcurveDirection::Disagrees {
                    reading.curves_apart = true;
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
                if reading.agreement == BoundaryAgreement::Measured {
                    boundary_gap = boundary_gap.max(pcurve_chain_gap(
                        carrier_index,
                        &surface_id,
                        &pcurves,
                        [start, end],
                        carrier_agreement_tolerance,
                        ctx,
                    )?);
                }
                let (item_sense, pcurve_direction) =
                    if pcurve_direction == PcurveDirection::ReversedModelCurve {
                        (segment.sense.reversed(), PcurveDirection::Traversal)
                    } else {
                        (segment.sense, pcurve_direction)
                    };
                items.push(BoundaryItem {
                    model_curve,
                    sense: item_sense,
                    parameter_curves_authoritative,
                    source_edge,
                    start,
                    end,
                    pcurves,
                    pcurve_direction,
                });
            }
            if retry_shift.is_some() {
                break;
            }
            if !boundary_valid {
                if is_inner {
                    dropped_inner = true;
                    face_dependencies.truncate(b_deps_len);
                    reading.curves_apart = b_curves_apart;
                    continue;
                }
                valid = false;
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
            let ring_gap = items.first().map_or(0.0, |first| {
                let next_items = items.iter().skip(1).chain(std::iter::once(first));
                items
                    .iter()
                    .zip(next_items)
                    .map(|(item, next)| {
                        let (_, end) = traversal(item);
                        let (next_start, _) = traversal(next);
                        end.get().distance(next_start.get())
                    })
                    .fold(0.0, f64::max)
            });
            let stated_sewing = tolerance_policy.topology_sewing;
            if ring_gap > stated_sewing.max(boundary_tolerance) {
                reading.curves_apart = true;
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("ordered boundary segments do not form a closed ring"),
                );
                if is_inner {
                    dropped_inner = true;
                    face_dependencies.truncate(b_deps_len);
                    reading.curves_apart = b_curves_apart;
                    continue;
                }
                valid = false;
                break;
            }
            boundary_gap = boundary_gap.max(ring_gap);
            let sewing_tolerance = stated_sewing.max(boundary_gap);
            // The ends of the only edge of a boundary are as far apart as its gap.
            if items.len() > 1
                && items.iter().any(|item| {
                    let length = item.start.get().distance(item.end.get());
                    sewing_tolerance > stated_sewing
                        && length > stated_sewing
                        && length <= 2.0 * sewing_tolerance
                })
            {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("the distance between boundary curves covers a boundary edge"),
                );
                if is_inner {
                    dropped_inner = true;
                    face_dependencies.truncate(b_deps_len);
                    reading.curves_apart = b_curves_apart;
                    continue;
                }
                valid = false;
                break;
            }
            widest_gap = widest_gap.max(boundary_gap);
            face_tolerance = face_tolerance.max(sewing_tolerance);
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
        if let Some(shift) = retry_shift {
            arc_angle_shift = Some(shift);
            continue;
        }
        break;
    }
    if !valid {
        return Ok(TrimmedEntryOutcome {
            losses,
            recorded_points,
            recorded_surface,
            staged: None,
        });
    }
    if reading.agreement == BoundaryAgreement::Measured && widest_gap > carrier_agreement_tolerance
    {
        super::push_attributed_loss(
            &mut losses,
            entry,
            IgesLossCode::BoundaryCurvesApart,
            format_args!(
                "IGES entity type {} form {}: the curves of a boundary lie up to {widest_gap:e} \
                 millimetres apart, beyond the minimum resolution; the boundary takes that \
                 distance as its tolerance",
                entry.entity_type, entry.form,
            ),
        );
    }
    let windings = if surface_kind == BoundarySurfaceKind::Trimmed {
        let support = winding::TrimmedSupport {
            index: carrier_index,
            surface_id: &surface_id,
            geometry: &support_geometry,
            stated: stated_parameters,
            resolution: global.minimum_resolution_mm(),
            fit_tolerance: face_tolerance,
        };
        winding::trimmed_boundary_windings(
            drafts.iter().map(|(_, sequence, items, _)| {
                (items.as_slice(), explicit_outer_sequence == Some(*sequence))
            }),
            &support,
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
        let Some(use_ranges) = super::admit_value(
            use_ranges(&items, runs_backward),
            entry,
            super::LossDomain::Geometry,
            &mut losses,
        ) else {
            valid = false;
            break;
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
                &crate::ids::directory_entity(entry.sequence),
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
        let mut vertex_pairs = vertex_ids.chunks_exact(2);
        for (segment_index, item) in items.into_iter().enumerate() {
            let uses_run_backward = item.pcurves_run_backward() != runs_backward;
            let edge_id = crate::ids::edge(&stem.slot(boundary_index).slot(segment_index));
            let Some([start_vertex, end_vertex]) = vertex_pairs.next() else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("boundary vertex list does not match segment endpoints"),
                );
                valid = false;
                break;
            };
            let (start_vertex, end_vertex) = (start_vertex.clone(), end_vertex.clone());
            let carrier = match cadmpeg_ir::topology::EdgeCarrier::new(
                item.model_curve,
                item.source_edge
                    .param_range()
                    .map(cadmpeg_ir::scalar::FiniteVector::get),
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
                ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                    start_vertex,
                    end_vertex,
                )),
                tolerance: Some(
                    cadmpeg_ir::scalar::PositiveLength::from_assigned_positive_real(
                        checked_sewing_tolerance,
                    ),
                ),
                ..Edge::new(edge_id.clone(), carrier)
            });
            if item
                .pcurves
                .iter()
                .any(|(_, range)| cadmpeg_ir::scalar::FiniteVector::new(*range).is_none())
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
                        cadmpeg_ir::scalar::FiniteVector::new(parameter_range),
                        None,
                    ),
                });
                pcurve_uses.push(PcurveUse {
                    parameter_range: use_range,
                    ..PcurveUse::new(id)
                });
            }
            if uses_run_backward {
                pcurve_uses.reverse();
            }
            let coedge_id = coedge_ids[segment_index].clone();
            ctx.charge_entities(1, "iges_geometry_trimming")?;
            candidate.geometry_mut().coedges.push(Coedge {
                pcurves: pcurve_uses,
                ..Coedge::new(
                    coedge_id.clone(),
                    loop_id.clone(),
                    edge_id,
                    coedge_id,
                    match (item.sense, runs_backward) {
                        (Sense::Forward, false) | (Sense::Reversed, true) => Sense::Forward,
                        (Sense::Forward, true) | (Sense::Reversed, false) => Sense::Reversed,
                    },
                )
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
            staged: None,
        });
    }
    let Some(ring_points) =
        linear_boundary_ring_points(&linear_boundary_candidates, BoundarySpace::Parameter)
            .checked_add(linear_boundary_ring_points(
                &linear_boundary_candidates,
                BoundarySpace::Model,
            ))
    else {
        super::push_geometry_loss(
            &mut losses,
            entry,
            Cause::Undecoded,
            format_args!("linear boundary point count overflows usize"),
        );
        return Ok(TrimmedEntryOutcome {
            losses,
            recorded_points,
            recorded_surface,
            staged: None,
        });
    };
    let admitted = super::geometry::admit_planar_pairs(planar_budget, ring_points);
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
            staged: None,
        });
    }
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
        let derived_construction = crate::ids::procedural_surface(
            &crate::ids::Stem::directory(entry.sequence).part(crate::ids::Word::ImplicitOuter),
        );
        recorded_surface = Some((derived_surface_id.clone(), entry.sequence));
        ctx.charge_entities(1, "iges_geometry_trimming")?;
        candidate.geometry_mut().surfaces.push(Surface {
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
                        staged: None,
                    });
                }
            }),
            ..Surface::new(
                derived_surface_id.clone(),
                match support_geometry {
                    SurfaceGeometry::Procedural { cache: None, .. } => {
                        SurfaceGeometry::Procedural {
                            construction: derived_construction.clone(),
                            cache: None,
                        }
                    }
                    solved => solved,
                },
            )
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
                    staged: None,
                });
            }
        };

        ctx.charge_entities(1, "iges_geometry_trimming")?;
        candidate
            .geometry_mut()
            .add_procedural_surface(
                &derived_surface_id,
                ProceduralSurface::new(
                    derived_construction,
                    ProceduralSurfaceDefinition::CurveBounded {
                        support: surface_id.clone(),
                        boundaries: implicit_boundary_curves,
                        boundary_pcurves: implicit_boundary_pcurves,
                        implicit_outer: true,
                    },
                    record_bounds,
                ),
            )
            .map_err(CodecError::malformed)?;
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
                staged: None,
            });
        };
        Some(value)
    } else {
        None
    };
    let face_loops = match (explicit_outer_loop, dropped_inner) {
        (Some(outer), false) => {
            let inner = loop_ids.into_iter().filter(|id| *id != outer).collect();
            cadmpeg_ir::topology::FaceLoops::classified(outer, inner)
        }
        (outer, true) => {
            let inner = loop_ids
                .into_iter()
                .filter(|id| outer.as_ref() != Some(id))
                .collect();
            cadmpeg_ir::topology::FaceLoops::PartialClassified { outer, inner }
        }
        (None, false) => {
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
        tolerance: checked_face_tolerance,
        ..Face::new(
            face_id.clone(),
            shell_id.clone(),
            face_surface_id,
            Sense::Forward,
            face_loops,
        )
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
    candidate
        .geometry_mut()
        .bodies
        .push(Body::new(body_id.clone(), BodyKind::Sheet));
    candidate.model_mut().finalize();

    Ok(TrimmedEntryOutcome {
        losses,
        recorded_points,
        recorded_surface,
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
    let entries = crate::directory::seq_index(directory);
    let mut decoded = BTreeSet::new();
    let mut losses = Vec::new();
    let mut boundary_vertex_derivations = Vec::new();
    let mut boundaries = BTreeMap::new();
    let planar_pairs = super::geometry::PlanarPairBudget::new(limits);

    let mut carrier_index = ModelIndex::new_model_only(ir);

    let mut composite_index = std::sync::OnceLock::new();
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
        for member in super::structure::definition_member_pointers(record, count).flatten() {
            owner_definition_by_entity
                .entry(member)
                .or_insert(entry.sequence);
        }
    }
    let mut staged = Vec::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 142 && entry.form == 0)
    {
        let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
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
        let Some(surface) = pointer(record, CURVE_ON_SURFACE_SUPPORT) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("curve-on-surface surface pointer is invalid"),
            );
            continue;
        };
        let pcurve = pointer(record, CURVE_ON_SURFACE_PCURVE);
        if record
            .integer(CURVE_ON_SURFACE_PCURVE)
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
        let raw_model_curve = record.integer(CURVE_ON_SURFACE_CURVE);
        let model_curve = pointer(record, CURVE_ON_SURFACE_CURVE);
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
            let Some(pcurve_entry) = entries.get(pcurve_sequence) else {
                super::push_geometry_loss_needing(
                    &mut losses,
                    entry,
                    Some(pcurve_sequence),
                    Cause::Unreadable,
                    format_args!("parameter curve does not have entity-use flag 05"),
                );
                continue;
            };
            if !parameter_curve_use_flag_valid(pcurve_entry, global.global_table()) {
                super::push_attributed_loss(
                    &mut losses,
                    entry,
                    IgesLossCode::DirectoryMetadataNoncanonical,
                    format_args!(
                        "Directory D{} Type 142 parameter curve D{} does not have entity-use flag 05; retained",
                        entry.sequence, pcurve_sequence,
                    ),
                );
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
            preference: match (pcurve, model_curve, preference) {
                (None, _, _) | (Some(_), Some(_), 2) => Preference::ModelCurve,
                (Some(_), None, _) | (_, _, 1) => Preference::ParameterCurves,
                _ => Preference::Either,
            },
        }];
        boundaries.insert(entry.sequence, BoundaryDefinition { surface, segments });
        decoded.insert(entry.sequence);
    }
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 141 && entry.form == 0)
    {
        let Some(record) = super::require_geometry_record(&records, entry, &mut losses) else {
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
        let Some(surface) = pointer(record, BOUNDARY_SUPPORT) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("boundary support pointer is invalid"),
            );
            continue;
        };
        let Some(segment_count) = record
            .count(CurveUses::BOUNDARY.count)
            .filter(|count| *count > 0)
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("boundary segment count is not positive"),
            );
            continue;
        };
        let mut index = CurveUses::BOUNDARY.first();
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
            let sense = match index.checked_add(1).and_then(|at| record.integer(at)) {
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
            let Some(pcurve_count) = CurveUses::BOUNDARY
                .pcurve_count(index)
                .and_then(|at| record.count(at))
            else {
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
                let Some(pcurve) = CurveUses::BOUNDARY
                    .pcurve(index, pcurve_index)
                    .and_then(|at| pointer(record, at))
                else {
                    pcurves.clear();
                    break;
                };
                let Some(pcurve_entry) = entries.get(pcurve) else {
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
                    super::push_attributed_loss(
                        &mut losses,
                        entry,
                        IgesLossCode::DirectoryMetadataNoncanonical,
                        format_args!(
                            "Directory D{} Type 141 boundary pcurve D{} does not have entity-use flag 05; retained",
                            entry.sequence, pcurve,
                        ),
                    );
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
                preference: match preference {
                    1 => Preference::ModelCurve,
                    2 => Preference::ParameterCurves,
                    _ => Preference::Either,
                },
            });
            let Some(next) = CurveUses::BOUNDARY.next(index, pcurve_count) else {
                valid = false;
                break;
            };
            index = next;
        }
        if valid {
            boundaries.insert(entry.sequence, BoundaryDefinition { surface, segments });
            decoded.insert(entry.sequence);
        }
    }

    let mut joined_composites = Vec::new();
    for sequence in sequences.unjoined_composites() {
        let supports: BTreeSet<u32> = boundaries
            .values()
            .filter(|boundary| {
                boundary
                    .segments
                    .iter()
                    .any(|segment| segment.pcurves.contains(sequence))
            })
            .map(|boundary| boundary.surface)
            .collect();
        let mut forward = !supports.is_empty();
        let mut reversed_senses: Option<Vec<Sense>> = None;
        let mut consistent_reversal = !supports.is_empty();
        let mut all_closed = !supports.is_empty();
        for support in supports {
            match pcurve_joins_on_support(
                *sequence,
                support,
                &carrier_index,
                composite_index.get_or_init(|| CompositeIndex::from_ir(ir)),
                global,
                ctx,
            )? {
                SupportJoin::Forward { closed } => {
                    consistent_reversal = false;
                    all_closed &= closed;
                }
                SupportJoin::Reversed { senses, closed } => {
                    forward = false;
                    all_closed &= closed;
                    match &reversed_senses {
                        None => reversed_senses = Some(senses),
                        Some(existing) if existing == &senses => {}
                        Some(_) => consistent_reversal = false,
                    }
                }
                SupportJoin::Disjoined => {
                    forward = false;
                    consistent_reversal = false;
                    all_closed = false;
                }
            }
        }
        if forward {
            joined_composites.push((*sequence, None, all_closed));
            continue;
        }
        if let (Some(entry), true, Some(senses)) =
            (entries.get(*sequence), consistent_reversal, reversed_senses)
        {
            let reversed = senses
                .iter()
                .filter(|sense| **sense == Sense::Reversed)
                .count();
            super::composite::charge_reversed_child_composite(
                &mut losses,
                entry,
                reversed,
                senses.len(),
            );
            joined_composites.push((*sequence, Some(senses), all_closed));
        } else if let Some(entry) = entries.get(*sequence) {
            super::composite::charge_unjoined_composite(&mut losses, entry);
        }
    }
    if !joined_composites.is_empty() {
        drop(edges_by_curve);
        drop(carrier_index);
        for (sequence, senses, closed) in joined_composites {
            let curve_id = crate::ids::curve(&crate::ids::Stem::directory(sequence));
            if let Some(cadmpeg_ir::geometry::CurveGeometry::Solved(
                SolvedCurveGeometry::Composite { segments, .. },
            )) = ir
                .geometry
                .curves
                .iter_mut()
                .find(|curve| curve.id == curve_id)
                .map(|curve| &mut curve.geometry)
            {
                let count = segments.len();
                if let Some(senses) = senses {
                    if count == senses.len() {
                        for (index, (segment, sense)) in segments.iter_mut().zip(senses).enumerate()
                        {
                            segment.same_sense = sense == Sense::Forward;
                            segment.transition = if closed
                                || index.checked_add(1).is_some_and(|next| next < count)
                            {
                                cadmpeg_ir::geometry::CompositeCurveTransition::Continuous
                            } else {
                                cadmpeg_ir::geometry::CompositeCurveTransition::Discontinuous
                            };
                        }
                    }
                } else {
                    for (index, segment) in segments.iter_mut().enumerate() {
                        segment.transition =
                            if closed || index.checked_add(1).is_some_and(|next| next < count) {
                                cadmpeg_ir::geometry::CompositeCurveTransition::Continuous
                            } else {
                                cadmpeg_ir::geometry::CompositeCurveTransition::Discontinuous
                            };
                    }
                }
            }
        }
        carrier_index = ModelIndex::new_model_only(ir);
        composite_index = std::sync::OnceLock::new();
        edges_by_curve = BTreeMap::new();
        for edge in &ir.geometry.edges {
            if let Some(curve) = edge.curve() {
                edges_by_curve.entry(curve).or_default().push(edge);
            }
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
                    planar_pairs.work(),
                    ctx,
                )?;
                apply_trimmed_outcome(outcome, &mut losses, sequences, &mut staged);
            }
        } else {
            let chunks: Vec<&[&DirectoryEntry]> = trimmed_entries.chunks(TRIMMED_CHUNK).collect();
            let committed = ctx.fork_prefix_with_work(
                schedule.workers,
                &chunks,
                planar_pairs.work(),
                |fork_ctx, shared_budget, chunk| {
                    let mut local_pcurves = SharedPcurves::default();
                    Some(
                        chunk
                            .iter()
                            .map(|entry| {
                                stage_trimmed_entry(
                                    entry,
                                    &read_ctx,
                                    &mut local_pcurves,
                                    shared_budget,
                                    fork_ctx,
                                )
                            })
                            .collect::<Result<Vec<_>, CodecError>>(),
                    )
                },
            );
            let committed_chunks = committed.len();
            for items in committed {
                for item in items? {
                    apply_trimmed_outcome(item, &mut losses, sequences, &mut staged);
                }
            }
            for chunk in &chunks[committed_chunks..] {
                for entry in *chunk {
                    let outcome = stage_trimmed_entry(
                        entry,
                        &read_ctx,
                        &mut shared_pcurves,
                        planar_pairs.work(),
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
                let committed = if sheet_fallback {
                    match commit_session.commit_model_or_return(draft)? {
                        Ok(()) => true,
                        Err((mut draft, _)) => {
                            for body in &mut draft.geometry_mut().bodies {
                                body.kind = cadmpeg_ir::topology::BodyKind::Sheet;
                            }
                            commit_session.commit_model(draft)?.is_ok()
                        }
                    }
                } else {
                    commit_session.commit_model(draft)?.is_ok()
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
pub(super) mod winding;

#[cfg(test)]
mod tests;
