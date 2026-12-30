// SPDX-License-Identifier: Apache-2.0
//! STEP representation units, placements, and geometry carriers.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::ids::{key_word, kind};
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use super::{
    entity_type, inherited_attribute, listed_pcurves, named_parameter, record_values,
    step_instance_id, RecordExt, ValueExt, SURFACE_CURVE_NAMES,
};
use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::edge_range::{forward_range, model_curve_period, vertex_parameters};
use cadmpeg_ir::eval::nurbs_curve_parameter_near_point;
use cadmpeg_ir::eval::offset_nurbs::{offset_nurbs, OffsetFit};
use cadmpeg_ir::geometry::legacy_cache::{LegacyCache, ProceduralGeometryError};
use cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain;
use cadmpeg_ir::geometry::nurbs::{
    index_knots, KnotVector, NurbsCurve, NurbsSurface, NurbsSurfaceAxis,
};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::{
    CompositeCurveSegment, CompositeCurveTransition, Curve, CurveGeometry, ProceduralCurve,
    ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    AttributeId, CurveId, EdgeId, IdentityKey, PcurveId, PointId, ProceduralCurveId,
    ProceduralSurfaceId, SurfaceId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{
    Angle, FiniteReal, NonNegativeLength, NonZeroLength, PositiveLength, PositiveReal,
};
use cadmpeg_ir::scalar::{HypotDirection2, OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::topology::Point;
use cadmpeg_ir::transform::{Transform, Transform2};
use cadmpeg_ir::unknown::part::Cause;

use crate::geometry::knot_domain;
use crate::ids;
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};

use super::claims::Claims;
use super::index::{CarrierIndex, CurveIndex, PointIndex, SurfaceIndex};
use super::placement2::{direction2_of, pair2, resolve_placement2};
use super::topology::pcurve_has_angular_parameterization;
use super::{opaque_record_id, StageOutcome};

mod units;
use self::units::assigned_units;
pub(super) use self::units::{
    assigned_units_of, context_angle_unit_symbol, context_length_unit_symbol,
};

const EPS_GEOMETRY_READ_COARSE_GEOMETRY: f64 = 1.0e-6;
const EPS_GEOMETRY_READ_GEOMETRY: f64 = 1.0e-9;
const EPS_GEOMETRY_READ_EXACT_GEOMETRY: f64 = 1.0e-12;

const OFFSET_FIT_WORK: usize = 1 << 26;
const OFFSET_FIT_WORK_PER_RECORD: usize = 1 << 10;

macro_rules! geometry_or_none {
    ($value:expr) => {
        match $value {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

#[derive(Clone, Copy)]
enum FreeCarrier {
    Curve(usize),
    Point(usize),
    Surface(usize),
}

fn attach_geometry_source(ir: &mut CadIr, carrier: FreeCarrier, id: u64, name: Option<&str>) {
    let (source, named) = match carrier {
        FreeCarrier::Curve(index) => {
            let curve = &mut ir.geometry.curves[index];
            (
                &mut curve.source_object,
                NamedCarrier::Curve(curve.id.clone()),
            )
        }
        FreeCarrier::Point(index) => {
            let point = &mut ir.geometry.points[index];
            (
                &mut point.source_object,
                NamedCarrier::Point(point.id.clone()),
            )
        }
        FreeCarrier::Surface(index) => {
            let surface = &mut ir.geometry.surfaces[index];
            (
                &mut surface.source_object,
                NamedCarrier::Surface(surface.id.clone()),
            )
        }
    };
    if source.is_some() {
        return;
    }
    *source = Some(super::step_source_association(id));
    if let Some(name) = name {
        push_name_attribute(ir, named, name.to_owned());
    }
}

enum NamedCarrier {
    Curve(CurveId),
    Point(PointId),
    Surface(SurfaceId),
}

fn push_name_attribute(ir: &mut CadIr, carrier: NamedCarrier, name: String) {
    let (key, target) = match carrier {
        NamedCarrier::Curve(id) => (
            cadmpeg_ir::identity_key!("curve.").then(id.key()),
            AttributeTarget::Curve(id),
        ),
        NamedCarrier::Point(id) => (
            cadmpeg_ir::identity_key!("point.").then(id.key()),
            AttributeTarget::Point(id),
        ),
        NamedCarrier::Surface(id) => (
            cadmpeg_ir::identity_key!("surface.").then(id.key()),
            AttributeTarget::Surface(id),
        ),
    };
    ir.model.attributes.push(SourceAttribute {
        values: vec![Some(AttributeValue::String(name))],
        ..SourceAttribute::new(
            AttributeId::from(ids::data(kind!("attribute"), key)),
            target.into(),
            "name".to_owned(),
        )
    });
}

pub(super) struct GeometryData {
    pub(super) points: BTreeMap<u64, FinitePoint3>,
    pub(super) directions: BTreeMap<u64, UnitVector3>,
    pub(super) vectors: BTreeMap<u64, Vector3>,
    pub(super) placements: BTreeMap<u64, (FinitePoint3, UnitVector3, UnitVector3)>,
    pub(super) transformation_operators: BTreeMap<u64, Transform>,
    pub(super) units: UnitScales,
    pub(super) length_unit_record: crate::native::StepLengthUnitRecord,
    pub(super) locally_refined: Vec<crate::locally_refined::StepLocallyRefinedSplineRecord>,
    pub(super) uncertainties: ContextUncertainties,
    pub(super) unplaced_curve_sets: BTreeSet<u64>,
}

pub(super) struct ContextUncertainties {
    pub(super) by_context: BTreeMap<u64, Vec<PositiveLength>>,
    pub(super) disagreement: Option<(Vec<PositiveLength>, usize)>,
}

pub(super) fn placement_transform(
    (origin, z_axis, x_axis): (FinitePoint3, UnitVector3, UnitVector3),
) -> Option<Transform> {
    let origin = origin.get();
    let z_axis = z_axis.as_raw();
    let x_axis = x_axis.as_raw();
    let y_axis = Vector3::new(
        z_axis.y * x_axis.z - z_axis.z * x_axis.y,
        z_axis.z * x_axis.x - z_axis.x * x_axis.z,
        z_axis.x * x_axis.y - z_axis.y * x_axis.x,
    );
    let placement_basis = [
        [x_axis.x, y_axis.x, z_axis.x],
        [x_axis.y, y_axis.y, z_axis.y],
        [x_axis.z, y_axis.z, z_axis.z],
    ];
    let mut rows = Transform::identity().affine_rows();
    for row in 0..3 {
        for column in 0..3 {
            rows[row][column] = placement_basis[row][column];
        }
    }
    rows[0][3] = origin.x;
    rows[1][3] = origin.y;
    rows[2][3] = origin.z;
    Transform::affine(rows)
}

/// Returns each tolerance computed for an edge whose vertex lies off its
/// carrier.
pub(super) fn infer_edge_parameter_ranges(
    ir: &mut CadIr,
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<EdgeId, PositiveLength>, CodecError> {
    let mut computed = BTreeMap::new();
    let mut needed = false;
    for edge in &ir.geometry.edges {
        if edge.param_range().is_none() && edge.curve().is_some() {
            needed = true;
            break;
        }
    }
    if !needed {
        return Ok(computed);
    }
    let model_index = cadmpeg_ir::index::ModelIndex::build(ir);
    let tolerance = model_index.ir().tolerances.linear.get();
    let mut inferred = Vec::new();
    for (edge_index, edge) in ir.geometry.edges.iter().enumerate() {
        if edge.param_range().is_some() {
            continue;
        }
        let (Some(curve), Some(ends)) = (edge.curve(), &edge.ends) else {
            continue;
        };
        let Some(start_vertex) =
            model_index.vertices(ends.start.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            continue;
        };
        let Some(end_vertex) =
            model_index.vertices(ends.end.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            continue;
        };
        let Some(start) = model_index.points(
            start_vertex.point.as_str(),
            cadmpeg_ir::index::StandardIndex,
        ) else {
            continue;
        };
        let Some(end) =
            model_index.points(end_vertex.point.as_str(), cadmpeg_ir::index::StandardIndex)
        else {
            continue;
        };
        let Some(geometry) = model_index
            .curves(curve.as_str(), cadmpeg_ir::index::StandardIndex)
            .map(|curve| &curve.geometry)
        else {
            continue;
        };
        let Some(solved) = geometry.solved() else {
            continue;
        };
        if matches!(
            solved.unplaced(),
            SolvedCurveGeometry::Composite { .. } | SolvedCurveGeometry::Unknown { .. }
        ) {
            continue;
        }
        let fit = model_index
            .procedural_curves_for_curve(curve.as_str(), cadmpeg_ir::index::StandardIndex)
            .and_then(|constructions| constructions.last())
            .and_then(|construction| construction.cache_fit_tolerance())
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get);
        let allowance = [
            edge.tolerance.map(PositiveLength::get),
            start_vertex.tolerance.map(PositiveLength::get),
            end_vertex.tolerance.map(PositiveLength::get),
            fit,
        ]
        .into_iter()
        .flatten()
        .fold(tolerance, f64::max);
        let (start, end) = (start.position().get(), end.position().get());
        let start_offset = conic_irreducible_offset(solved, start, allowance);
        let end_offset = conic_irreducible_offset(solved, end, allowance);
        let closed = ends.start == ends.end;
        let drop_range = |losses: &mut Vec<LossNote>, reason: &str| {
            losses.push(StepLossCode::EdgeVertexOffCarrier.note(format!(
                "edge {}: parameter range could not be inferred ({reason}); leaving param_range unstated",
                edge.id
            )));
        };
        let ends_with_tol = [
            (start, allowance + start_offset.unwrap_or(0.0)),
            (end, allowance + end_offset.unwrap_or(0.0)),
        ];
        let directed = directed_curve_range(ctx, &model_index, curve, ends_with_tol, closed)?;
        if directed.is_none() && model_curve_period(&model_index, curve).is_none() {
            if let Some(parameters) = vertex_parameters(ctx, &model_index, curve, ends_with_tol)? {
                if parameters[1] <= parameters[0] {
                    losses.push(StepLossCode::DecodeWarning.note(format!(
                        "edge {}: vertex parameters [{}, {}] do not increase along non-periodic curve {curve}; parameter range omitted",
                        edge.id, parameters[0], parameters[1]
                    )));
                    continue;
                }
            }
        }
        let range = match directed {
            Some(range) => (
                range,
                start_offset
                    .into_iter()
                    .chain(end_offset)
                    .fold(0.0f64, f64::max),
            ),
            None if cadmpeg_ir::eval::edge_range::analytic_fallback_allowed(
                solved, start, allowance,
            ) && cadmpeg_ir::eval::edge_range::analytic_fallback_allowed(
                solved, end, allowance,
            ) =>
            {
                let Some(params) = vertex_parameters(
                    ctx,
                    &model_index,
                    curve,
                    [(start, f64::MAX), (end, f64::MAX)],
                )?
                else {
                    drop_range(losses, "analytic endpoint inversion failed");
                    continue;
                };
                let Some(range) =
                    edge_parameter_range(model_curve_period(&model_index, curve), params, closed)
                else {
                    drop_range(losses, "analytic endpoints gave an empty parameter range");
                    continue;
                };
                let worst = cadmpeg_ir::eval::edge_range::worst_endpoint_offset(
                    ctx,
                    &model_index,
                    curve,
                    [start, end],
                    params,
                )?;
                (range, worst)
            }
            None => {
                drop_range(
                    losses,
                    "endpoints outside tolerance without analytic fallback",
                );
                continue;
            }
        };
        let (range, worst) = range;
        let mut edge_tolerance = None;
        if worst > allowance {
            edge_tolerance = cadmpeg_ir::scalar::PositiveLength::new(tolerance + worst);
            let carried = edge_tolerance.map_or_else(String::new, |bound| {
                format!("; the edge carries {:.6e} as its tolerance", bound.get())
            });
            losses.push(StepLossCode::EdgeVertexOffCarrier.note(format!(
                "edge {}: a vertex lies {worst:.6e} off its carrier, \
                 {:.0}x the document's stated accuracy of {tolerance:.6e}; the arc's \
                 parameter range was derived from the carrier's own closed form, which \
                 the offset cannot change, and the vertex was transferred as \
                 authored{carried}",
                edge.id,
                worst / tolerance
            )));
        }
        inferred.push((edge_index, range, edge_tolerance));
    }
    drop(model_index);

    for (index, range, edge_tolerance) in inferred {
        if let Some(edge) = ir.geometry.edges.get_mut(index) {
            let curve = edge.curve().cloned();
            edge.carrier = cadmpeg_ir::topology::EdgeCarrier::new(curve, Some(range))
                .map_err(CodecError::malformed)?;
            let raised = edge_tolerance.filter(|bound| {
                edge.tolerance
                    .is_none_or(|stated| stated.get() < bound.get())
            });
            if let Some(bound) = raised {
                edge.tolerance = Some(bound);
                computed.insert(edge.id.clone(), bound);
            }
        }
    }
    Ok(computed)
}

/// The part of a vertex's distance to a circular carrier that NO parameter can
/// remove, or `None` where the document tolerance must stand.
///
/// The inversion takes a circle's parameter from the vertex's in-plane
/// components alone -- `atan2` of its projections on the reference and
/// transverse directions -- so the axial offset and the radial error survive
/// every choice of parameter. Validating the total 3D distance therefore
/// rejects a parameter that is exact, for a defect the parameter cannot repair,
/// and the whole body is lost downstream when it does. Returning the
/// irreducible part lets the caller admit exactly that much and no more: the
/// bound is MEASURED off the vertex rather than chosen, so there is no
/// threshold here to tune or to justify.
///
/// `None` for every non-circular carrier, leaving their admission untouched,
/// and `None` on the axis, where `atan2` returns a defined value that means
/// nothing -- the one conic case the distance check was right to refuse, and it
/// stays refused. "On the axis" is an in-plane distance within `tolerance`, not
/// exactly zero: a vertex a rounding error off the axis has an angle that is
/// pure noise, and it is refused the same way.
///
/// A degenerate circle (non-positive or non-finite radius, a frame that is not
/// orthonormal) is unrepresentable: `CircleCurve`'s fields are checked types.
fn conic_irreducible_offset(
    geometry: &SolvedCurveGeometry,
    point: Point3,
    tolerance: f64,
) -> Option<f64> {
    let (in_plane, offset) = cadmpeg_ir::eval::edge_range::conic_frame_projection(geometry, point)?;
    (in_plane > tolerance).then_some(offset?)
}

pub(super) fn directed_curve_range(
    ctx: &DecodeContext<'_>,
    index: &cadmpeg_ir::index::ModelIndex<'_>,
    curve: &CurveId,
    ends: [(Point3, f64); 2],
    closed: bool,
) -> Result<Option<[f64; 2]>, CodecError> {
    let Some(parameters) = vertex_parameters(ctx, index, curve, ends)? else {
        return Ok(None);
    };
    Ok(edge_parameter_range(
        model_curve_period(index, curve),
        parameters,
        closed,
    ))
}

fn edge_parameter_range(
    period: Option<IncreasingParameterInterval>,
    parameters: [f64; 2],
    closed: bool,
) -> Option<[f64; 2]> {
    let Some(period) = period else {
        return (parameters[1] > parameters[0]).then_some(parameters);
    };
    let [lower, upper] = period.endpoints();
    let seam = (0.5 * upper - 0.5 * lower) * (2.0 * EPS_GEOMETRY_READ_GEOMETRY);
    let [start, end] = forward_range(parameters, period, seam)?;
    let turn = upper + (start - lower);
    if closed && (end - start <= seam || turn - end <= seam) {
        return forward_range([start; 2], period, seam);
    }
    (closed || end < turn).then_some([start, end])
}

pub(super) struct UnitScales {
    default_length: PositiveReal,
    default_angle: PositiveReal,
    length: BTreeMap<u64, PositiveReal>,
    angle: BTreeMap<u64, PositiveReal>,
}

impl UnitScales {
    pub(super) fn length(&self, ids: impl IntoIterator<Item = u64>) -> PositiveReal {
        ids.into_iter()
            .find_map(|id| self.length.get(&id).copied())
            .unwrap_or(self.default_length)
    }

    pub(super) fn angle(&self, ids: impl IntoIterator<Item = u64>) -> PositiveReal {
        ids.into_iter()
            .find_map(|id| self.angle.get(&id).copied())
            .unwrap_or(self.default_angle)
    }
}

#[derive(Clone, Copy)]
enum CurveParameterUnit {
    Length,
    Angle,
    Unitless,
}

impl CurveParameterUnit {
    fn scale(self, length_scale: f64, angle_scale: f64) -> f64 {
        match self {
            Self::Length => length_scale,
            Self::Angle => angle_scale,
            Self::Unitless => 1.0,
        }
    }

    fn scale_positive(self, length_scale: PositiveReal, angle_scale: PositiveReal) -> PositiveReal {
        match self {
            Self::Length => length_scale,
            Self::Angle => angle_scale,
            Self::Unitless => PositiveReal::ONE,
        }
    }

    fn of_curve_record(record: &RawRecord) -> Option<Self> {
        if record.has_any_partial(&ANGLE_CURVES) {
            Some(Self::Angle)
        } else if record.has_any_partial(&UNITLESS_CURVES) {
            Some(Self::Unitless)
        } else {
            None
        }
    }

    fn of_solved_curve(geometry: &SolvedCurveGeometry) -> Option<Self> {
        match geometry {
            SolvedCurveGeometry::Line(_) => Some(Self::Length),
            SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => Some(Self::Angle),
            SolvedCurveGeometry::Parabola(_)
            | SolvedCurveGeometry::Hyperbola(_)
            | SolvedCurveGeometry::Nurbs(_)
            | SolvedCurveGeometry::Polyline(_) => Some(Self::Unitless),
            SolvedCurveGeometry::Transformed(_)
            | SolvedCurveGeometry::Degenerate(_)
            | SolvedCurveGeometry::Composite { .. }
            | SolvedCurveGeometry::Unknown { .. } => None,
        }
    }
}

const ANGLE_CURVES: [&str; 2] = ["CIRCLE", "ELLIPSE"];
const UNITLESS_CURVES: [&str; 7] = [
    "PARABOLA",
    "HYPERBOLA",
    "POLYLINE",
    "B_SPLINE_CURVE_WITH_KNOTS",
    "UNIFORM_CURVE",
    "QUASI_UNIFORM_CURVE",
    "BEZIER_CURVE",
];
const DERIVED_CURVES: [&str; 3] = ["CURVE_REPLICA", "TRIMMED_CURVE", "OFFSET_CURVE_3D"];

#[derive(Default)]
struct CurveParameterScales {
    scales: BTreeMap<u64, CurveParameterScale>,
    unresolved_lines: RefCell<BTreeSet<u64>>,
}

#[derive(Clone, Copy)]
enum CurveParameterScale {
    Stated(FiniteReal),
    LengthUnit { line: u64, scale: PositiveReal },
}

impl CurveParameterScales {
    fn resolve(exchange: &Exchange, unit_scales: &UnitScales) -> Self {
        let mut scales = BTreeMap::<u64, Option<CurveParameterScale>>::new();
        let mut walk = Vec::new();
        let curves = [
            &["LINE"][..],
            &ANGLE_CURVES,
            &UNITLESS_CURVES,
            &DERIVED_CURVES,
            &SURFACE_CURVE_NAMES,
        ]
        .concat();
        for (start, _) in exchange.entities_any(&curves) {
            let mut id = start;
            let scale = loop {
                if let Some(&scale) = scales.get(&id) {
                    break scale;
                }
                scales.insert(id, None);
                walk.push(id);
                match curve_parameter_step(id, exchange, unit_scales) {
                    CurveParameterStep::Scale(scale) => break Some(scale),
                    CurveParameterStep::Parent(parent) => id = parent,
                    CurveParameterStep::Absent => break None,
                }
            };
            for id in walk.drain(..) {
                scales.insert(id, scale);
            }
        }
        Self {
            scales: scales
                .into_iter()
                .filter_map(|(id, scale)| Some((id, scale?)))
                .collect(),
            unresolved_lines: RefCell::default(),
        }
    }

    fn of(&self, curve: u64) -> Option<f64> {
        Some(match *self.scales.get(&curve)? {
            CurveParameterScale::Stated(scale) => scale.get(),
            CurveParameterScale::LengthUnit { line, scale } => {
                self.unresolved_lines.borrow_mut().insert(line);
                scale.get()
            }
        })
    }

    fn into_losses(self) -> impl Iterator<Item = LossNote> {
        self.unresolved_lines.into_inner().into_iter().map(|line| {
            StepLossCode::LineParameterScaleUnresolved.note(format!(
                "LINE #{line} parameter scale did not resolve; the document length scale was used"
            ))
        })
    }
}

enum CurveParameterStep {
    Scale(CurveParameterScale),
    Parent(u64),
    Absent,
}

fn curve_parameter_step(
    id: u64,
    exchange: &Exchange,
    unit_scales: &UnitScales,
) -> CurveParameterStep {
    let Some(record) = exchange.records().get(id) else {
        return CurveParameterStep::Absent;
    };
    let is_any = |names: &[&str]| record.has_any_partial(names);
    if record.partial("LINE").is_some() {
        let unit = unit_scales.length([id]);
        let stated = named_parameter(record, "LINE", 2)
            .and_then(Value::reference)
            .and_then(|vector| exchange.records().get(vector))
            .filter(|vector| vector.partial("VECTOR").is_some())
            .and_then(|vector| named_parameter(vector, "VECTOR", 2))
            .and_then(Value::number)
            .and_then(PositiveReal::new)
            .and_then(|magnitude| FiniteReal::new(magnitude.get() * unit.get()));
        return CurveParameterStep::Scale(stated.map_or(
            CurveParameterScale::LengthUnit {
                line: id,
                scale: unit,
            },
            CurveParameterScale::Stated,
        ));
    }
    if let Some(unit) = CurveParameterUnit::of_curve_record(record) {
        return CurveParameterStep::Scale(CurveParameterScale::Stated(FiniteReal::from(
            unit.scale_positive(unit_scales.length([id]), unit_scales.angle([id])),
        )));
    }
    let parent = DERIVED_CURVES
        .into_iter()
        .find_map(|name| {
            named_parameter(record, name, 1)
                .and_then(Value::reference)
                .and_then(|parent| curve_carrier_record(parent, exchange))
        })
        .or_else(|| {
            is_any(&SURFACE_CURVE_NAMES)
                .then(|| surface_curve_basis(record))
                .flatten()
        });
    match parent {
        Some(parent) => CurveParameterStep::Parent(parent),
        None => CurveParameterStep::Absent,
    }
}

pub(super) fn decode(
    exchange: &Exchange,
    ir: &mut CadIr,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<(StageOutcome<GeometryData>, CarrierIndex), CodecError> {
    let mut procedural_admission = cadmpeg_ir::brep::procedural::ProceduralIndex::new(&ir.geometry);

    let mut losses = Vec::new();
    let units::DocumentLengthUnitOutcome {
        scale,
        record: length_unit_record,
        loss: length_unit_loss,
    } = units::resolve_document_length_unit(exchange, ctx)?;
    if let Some(loss) = length_unit_loss {
        losses.push(loss);
    }
    let angle_scale = match plane_angle_scale(exchange, ctx)? {
        AngleUnitScale::Resolved(scale) => scale,
        AngleUnitScale::Absent => {
            if !exchange.records().is_empty() {
                losses.push(StepLossCode::DocumentAngleUnitAssumed.note(
                    "no document plane-angle unit is assigned; angles are assumed to be radians",
                ));
            }
            PositiveReal::ONE
        }
        AngleUnitScale::Unresolved => {
            if !exchange.records().is_empty() {
                losses.push(StepLossCode::DocumentAngleUnitUnresolved.note(
                    "the document plane-angle unit did not resolve; angles are unscaled and reported as radians",
                ));
            }
            PositiveReal::ONE
        }
    };
    degree_factor_corrections(exchange, &mut losses, ctx)?;
    let unit_scales = resolve_unit_scales(exchange, scale, angle_scale, &mut losses, ctx)?;
    let angle_scale = angle_scale.get();
    let source_curve_parameter_scales = CurveParameterScales::resolve(exchange, &unit_scales);
    let mut typed = Claims::default();
    let mut apll_point_names = BTreeMap::new();
    let mut vectors = BTreeMap::new();
    let mut vectors2 = BTreeMap::new();
    let mut placements = BTreeMap::new();
    let mut placements2 = BTreeMap::new();
    let (projection, by_context) = linear_uncertainty(exchange, ctx)?;
    let mut disagreement = None;
    match projection {
        LinearUncertainty::Value(uncertainty) => ir.tolerances.linear = uncertainty,
        LinearUncertainty::Empty { unresolved } => {
            if unresolved > 0 {
                losses.push(StepLossCode::UncertaintyLengthUnresolved.note(format!(
                    "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT has no resolvable length measure and {unresolved} unresolved measure(s); the linear tolerance was not transferred"
                )));
            }
        }
        LinearUncertainty::Ambiguous {
            first,
            second,
            rest,
            unresolved,
        } => {
            let values = [first, second].into_iter().chain(rest).collect();
            disagreement = Some((values, unresolved));
        }
    }
    let uncertainties = ContextUncertainties {
        by_context,
        disagreement,
    };

    let mut point_entries = Vec::new();
    let mut point2_entries = Vec::new();
    let mut direction_entries = Vec::new();
    let mut direction2_entries = Vec::new();
    for (id, record) in exchange.entities_any(&[
        "APLL_POINT",
        "APLL_POINT_WITH_SURFACE",
        "CARTESIAN_POINT",
        "DIRECTION",
    ]) {
        match entity_type(
            record,
            &[
                "APLL_POINT",
                "APLL_POINT_WITH_SURFACE",
                "CARTESIAN_POINT",
                "DIRECTION",
            ],
        ) {
            Some(point_type @ ("APLL_POINT" | "APLL_POINT_WITH_SURFACE")) => {
                let record_scale = unit_scales.length([id]).get();
                if let Some(position) = apll_point_coordinates(record, point_type, record_scale) {
                    point_entries.push((id, position));
                    let source_name = super::decode_metadata_name(
                        exchange,
                        record,
                        id,
                        &[],
                        "APLL point name",
                        &mut losses,
                    );
                    apll_point_names.insert(id, source_name);
                } else {
                    exchange.lost().give_up_for(
                        id,
                        Cause::Unreadable,
                        &StepLossCode::DecodeWarning
                            .note(format!("{point_type} #{id} has invalid coordinates")),
                    );
                }
            }
            Some("CARTESIAN_POINT") => {
                let record_scale = unit_scales.length([id]).get();
                if let Some(position) =
                    named_coordinates(record, "CARTESIAN_POINT", 1, record_scale)
                {
                    point_entries.push((id, position));
                    typed.insert(id);
                } else if let Some([x, y]) = pair2(record, "CARTESIAN_POINT") {
                    point2_entries.push((id, Point2::new(x, y)));
                    typed.insert(id);
                } else {
                    exchange.lost().give_up_for(
                        id,
                        coordinates_cause(named_parameter(record, "CARTESIAN_POINT", 1)),
                        &StepLossCode::DecodeWarning
                            .note(format!("CARTESIAN_POINT #{id} has invalid coordinates")),
                    );
                }
            }
            Some("DIRECTION") => {
                if let Some(direction) =
                    vector3(named_parameter(record, "DIRECTION", 1), 1.0).and_then(normalize)
                {
                    direction_entries.push((id, direction));
                    typed.insert(id);
                } else if let Some(direction) = direction2_of(record) {
                    direction2_entries.push((id, direction));
                    typed.insert(id);
                } else {
                    exchange.lost().give_up_for(
                        id,
                        Cause::Unreadable,
                        &StepLossCode::DecodeWarning
                            .note(format!("DIRECTION #{id} is invalid or zero")),
                    );
                }
            }
            _ => {}
        }
    }
    let points = point_entries.into_iter().collect::<BTreeMap<_, _>>();
    let points2 = point2_entries.into_iter().collect::<BTreeMap<_, _>>();
    let directions = direction_entries.into_iter().collect::<BTreeMap<_, _>>();
    let directions2 = direction2_entries.into_iter().collect::<BTreeMap<_, _>>();
    let mut point_carriers = BTreeSet::new();
    for record in exchange.records().values() {
        if record
            .partials
            .iter()
            .any(|partial| partial.name == "VERTEX_POINT")
        {
            if let Some(id) = vertex_point_reference(record) {
                point_carriers.insert(id);
            }
        }
        if record
            .partials
            .iter()
            .any(|partial| super::representation::is_representation_name(&partial.name))
        {
            if let Some(items) = super::representation::items(record) {
                for id in items.filter(|id| points.contains_key(id)) {
                    point_carriers.insert(id);
                }
            }
        }
        if record.has_any_partial(&["GEOMETRIC_SET", "GEOMETRIC_CURVE_SET"]) {
            if let Some(items) = first_named_list(record, &["GEOMETRIC_SET", "GEOMETRIC_CURVE_SET"])
            {
                for id in items.filter(|id| points.contains_key(id)) {
                    point_carriers.insert(id);
                }
            }
        }
        if record
            .partials
            .iter()
            .any(|partial| partial.name == "POLY_LOOP")
        {
            if let Some(items) = first_named_list(record, &["POLY_LOOP"]) {
                for id in items.filter(|id| points.contains_key(id)) {
                    point_carriers.insert(id);
                }
            }
        }
        if is_apll_leader_line(record) {
            for parameter in record
                .partials
                .iter()
                .flat_map(|partial| partial.parameters.iter())
            {
                for id in super::reference::references(parameter, ctx) {
                    let id = id?;
                    if points.contains_key(&id) {
                        point_carriers.insert(id);
                    }
                }
            }
        }
        if let Some(item) = record
            .partials
            .iter()
            .find(|partial| {
                matches!(
                    partial.name.as_str(),
                    "GEOMETRIC_ITEM_SPECIFIC_USAGE" | "ITEM_IDENTIFIED_REPRESENTATION_USAGE"
                )
            })
            .and_then(|partial| partial.parameters.get(4))
            .and_then(Value::reference)
        {
            if points.contains_key(&item) {
                point_carriers.insert(item);
            }
        }
        if let Some(id) = super::presentation::styled_item_target(record) {
            if points.contains_key(&id) {
                point_carriers.insert(id);
            }
        }
    }
    for id in point_carriers {
        let Some(position) = points.get(&id).copied() else {
            continue;
        };
        let source_name = apll_point_names.remove(&id);
        let point_id = PointId::from(ids::data(kind!("point"), id));
        ir.geometry.points.push(Point::new(
            point_id.clone(),
            position,
            source_name
                .is_some()
                .then(|| super::step_source_association(id)),
        ));
        if let Some(Some(name)) = source_name {
            push_name_attribute(ir, NamedCarrier::Point(point_id), name);
        }
    }
    for (id, record) in exchange.entities("VECTOR") {
        if record.partial("VECTOR").is_some() {
            let record_scale = unit_scales.length([id]).get();
            let value = named_parameter(record, "VECTOR", 1)
                .and_then(Value::reference)
                .and_then(|direction| directions.get(&direction).copied())
                .zip(named_parameter(record, "VECTOR", 2).and_then(Value::number))
                .map(|(direction, magnitude)| direction.as_raw().scale(magnitude * record_scale));
            let value2 = named_parameter(record, "VECTOR", 1)
                .and_then(Value::reference)
                .and_then(|direction| directions2.get(&direction).copied())
                .zip(named_parameter(record, "VECTOR", 2).and_then(Value::number))
                .map(|(direction, magnitude)| {
                    let [u, v] = direction.get();
                    Point2::new(u * magnitude, v * magnitude)
                });
            if let Some(value) = value {
                vectors.insert(id, value);
                typed.insert(id);
            } else if let Some(value) = value2 {
                vectors2.insert(id, value);
                typed.insert(id);
            } else if !super::drop_with_lost(
                exchange,
                id,
                named_parameter(record, "VECTOR", 1).and_then(Value::reference),
            ) {
                exchange.lost().give_up_for(
                    id,
                    Cause::Unreadable,
                    &StepLossCode::DecodeWarning.note(format!(
                        "VECTOR #{id} has an invalid direction or magnitude"
                    )),
                );
            }
        }
    }
    for (id, record) in exchange.entities_any(&["AXIS2_PLACEMENT_3D", "AXIS1_PLACEMENT"]) {
        let Some(placement_type) = entity_type(record, &["AXIS2_PLACEMENT_3D", "AXIS1_PLACEMENT"])
        else {
            continue;
        };
        {
            let lost_direction = [2, 3]
                .into_iter()
                .filter_map(|index| {
                    named_parameter(record, placement_type, index).and_then(Value::reference)
                })
                .find(|&direction| super::instance_is_lost(exchange, direction));
            if let Some(direction) = lost_direction {
                exchange.lost().drop_with(id, direction);
                continue;
            }
            let (Ok(axis_opt), Ok(ref_opt)) = (
                optional_direction(named_parameter(record, placement_type, 2), &directions),
                optional_direction(named_parameter(record, placement_type, 3), &directions),
            ) else {
                exchange.lost().give_up_for(
                    id,
                    Cause::Unreadable,
                    &StepLossCode::DecodeWarning.note(format!(
                        "{placement_type} #{id} has an invalid axis or reference direction"
                    )),
                );
                continue;
            };
            let mut inferred_reference = false;
            let placement = named_parameter(record, placement_type, 1)
                .and_then(Value::reference)
                .and_then(|point| points.get(&point).copied())
                .map(|origin| {
                    let axis = axis_opt.unwrap_or(UnitVector3::Z_AXIS);
                    let reference = match ref_opt {
                        Some(reference) => {
                            if let Some(reference) =
                                axis.perpendicular_direction(*reference.as_raw())
                            {
                                reference
                            } else {
                                inferred_reference = true;
                                first_projected_axis(axis).unwrap_or(UnitVector3::X_AXIS)
                            }
                        }
                        None => first_projected_axis(axis).unwrap_or(UnitVector3::X_AXIS),
                    };
                    (origin, axis, reference)
                });
            if inferred_reference {
                losses.push(StepLossCode::PlacementReferenceInferred.note(format!(
                        "AXIS2_PLACEMENT_3D #{id} has a reference direction parallel to its axis; inferred an orthogonal reference"
                    )));
            }
            if let Some(placement) = placement {
                placements.insert(id, placement);
                typed.insert(id);
            } else if !super::drop_with_lost(
                exchange,
                id,
                named_parameter(record, placement_type, 1).and_then(Value::reference),
            ) {
                exchange.lost().give_up_for(
                    id,
                    Cause::Unreadable,
                    &StepLossCode::DecodeWarning
                        .note(format!("AXIS2_PLACEMENT_3D #{id} has an invalid location")),
                );
            }
        }
    }
    let unplaced_curve_sets = decode_tessellated_curve_sets(
        exchange,
        &unit_scales,
        &placements,
        ir,
        &mut typed,
        &mut losses,
        ctx,
    )?;
    let mut transformation_operators = BTreeMap::new();
    for (id, record) in exchange.entities("CARTESIAN_TRANSFORMATION_OPERATOR_3D") {
        if let Some(transform) = cartesian_transformation_operator(record, &points, &directions) {
            transformation_operators.insert(id, transform);
            typed.insert(id);
        } else if !super::drop_with_lost(exchange, id, direct_references(record)) {
            exchange.lost().give_up_for(
                id,
                Cause::Unreadable,
                &StepLossCode::DecodeWarning.note(format!(
                    "CARTESIAN_TRANSFORMATION_OPERATOR_3D #{id} has invalid axes, origin, or scale"
                )),
            );
        }
    }
    let mut transformation_operators2 = BTreeMap::new();
    for (id, record) in exchange
        .entities("CARTESIAN_TRANSFORMATION_OPERATOR_2D")
        .chain(exchange.entities("CARTESIAN_TRANSFORMATION_OPERATOR"))
        .filter(|(_, record)| {
            record
                .partial("CARTESIAN_TRANSFORMATION_OPERATOR_3D")
                .is_none()
        })
    {
        let name = if record
            .partial("CARTESIAN_TRANSFORMATION_OPERATOR_2D")
            .is_some()
        {
            "CARTESIAN_TRANSFORMATION_OPERATOR_2D"
        } else {
            "CARTESIAN_TRANSFORMATION_OPERATOR"
        };
        if let Some(transform) =
            cartesian_transformation_operator_2d(record, name, &points2, &directions2)
        {
            transformation_operators2.insert(id, transform);
            typed.insert(id);
        } else if !super::drop_with_lost(exchange, id, direct_references(record)) {
            exchange.lost().give_up_for(
                id,
                Cause::Unreadable,
                &StepLossCode::DecodeWarning
                    .note(format!("{name} #{id} has invalid axes, origin, or scale")),
            );
        }
    }
    for (id, record) in exchange.entities("AXIS2_PLACEMENT_2D") {
        if record.partial("AXIS2_PLACEMENT_2D").is_none() {
            continue;
        }
        let placement = resolve_placement2(
            record,
            |location| points2.get(&location).copied(),
            |direction| directions2.get(&direction).copied(),
        )
        .map(|(origin, x_axis)| (origin, x_axis, x_axis.quarter_turn()));
        if let Some(placement) = placement {
            placements2.insert(id, placement);
            typed.insert(id);
        } else if !super::drop_with_lost(
            exchange,
            id,
            [1, 2].into_iter().filter_map(|index| {
                named_parameter(record, "AXIS2_PLACEMENT_2D", index).and_then(Value::reference)
            }),
        ) {
            exchange.lost().give_up_for(
                id,
                Cause::Unreadable,
                &StepLossCode::DecodeWarning
                    .note(format!("AXIS2_PLACEMENT_2D #{id} has an invalid location")),
            );
        }
    }
    let mut pcurve_geometries = BTreeMap::<u64, (PcurveGeometry, BTreeSet<u64>)>::new();
    let mut plane_curve_records = super::drawing::curves::plane_curves(exchange);
    for (_, record) in exchange.entities("PCURVE") {
        if record.partial("PCURVE").is_none() {
            continue;
        }
        let representation_id = named_parameter(record, "PCURVE", 2).and_then(Value::reference);
        let Some(items) = representation_id
            .and_then(|representation| exchange.records().get(representation))
            .and_then(super::representation::items)
        else {
            continue;
        };
        let pcurve_angle_scale = representation_id.map_or(angle_scale, |representation| {
            unit_scales.angle([representation]).get()
        });
        let mut decoded = None;
        let mut decoded_count: usize = 0;
        for curve in items {
            if let Some(geometry) = decode_pcurve_geometry(
                curve,
                exchange,
                PcurveSources {
                    points: &points2,
                    vectors: &vectors2,
                    placements: &placements2,
                    transformations: &transformation_operators2,
                    angle_scale: pcurve_angle_scale,
                },
                &mut losses,
                &mut BTreeSet::new(),
                ctx,
            )? {
                decoded_count = decoded_count
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("PCURVE item count overflows usize"))?;
                decoded = Some((curve, geometry));
            }
        }
        if decoded_count == 1 {
            if let Some((curve, (geometry, records))) = decoded {
                for &record in &records {
                    plane_curve_records.insert(record);
                }
                pcurve_geometries.insert(curve, (geometry, records));
            }
        }
    }
    let mut curve_parameter_offsets = BTreeMap::<u64, f64>::new();
    let mut curve_parameter_sources = BTreeMap::<u64, u64>::new();
    let offset_fit_work = WorkBudget::new(
        exchange
            .records()
            .len()
            .checked_mul(OFFSET_FIT_WORK_PER_RECORD)
            .map_or(OFFSET_FIT_WORK, |work| work.max(OFFSET_FIT_WORK)),
    );
    let mut invalid_curves = BTreeMap::new();
    let mut invalid_surfaces = BTreeMap::new();
    for (id, record) in exchange.entities_any(LeafCurveEntity::NAMES) {
        let Some(curve_kind) = LeafCurveEntity::of(record) else {
            continue;
        };
        if plane_curve_records.contains(&id) {
            continue;
        }
        if curve_kind == LeafCurveEntity::BSplineWithKnots && record.simple_name().is_none() {
            continue;
        }
        let record_scale = unit_scales.length([id]).get();
        let mut parameter_offset = 0.0;
        let mut rejected = None;
        let geometry = match curve_kind {
            LeafCurveEntity::Line => named_parameter(record, "LINE", 1)
                .and_then(Value::reference)
                .and_then(|point| points.get(&point).copied())
                .zip(
                    named_parameter(record, "LINE", 2)
                        .and_then(Value::reference)
                        .and_then(|vector| vectors.get(&vector).copied())
                        .and_then(normalize),
                )
                .map(|(origin, direction)| {
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(
                        cadmpeg_ir::geometry::analytic::LineCurve::new(origin, direction),
                    ))
                }),
            LeafCurveEntity::Circle => named_parameter(record, "CIRCLE", 1)
                .and_then(Value::reference)
                .and_then(|placement| placements.get(&placement).copied())
                .zip(named_parameter(record, "CIRCLE", 2).and_then(Value::number))
                .and_then(|((center, axis, ref_direction), radius)| {
                    let frame = OrthonormalFrame3::from_units(axis, ref_direction)?;
                    let radius = PositiveLength::new(radius * record_scale)?;
                    Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                        cadmpeg_ir::geometry::analytic::CircleCurve::new(center, frame, radius),
                    )))
                }),
            LeafCurveEntity::Ellipse => named_parameter(record, "ELLIPSE", 1)
                .and_then(Value::reference)
                .and_then(|placement| placements.get(&placement).copied())
                .zip(named_parameter(record, "ELLIPSE", 2).and_then(Value::number))
                .zip(named_parameter(record, "ELLIPSE", 3).and_then(Value::number))
                .and_then(
                    |(((center, axis, reference_direction), first_radius), second_radius)| {
                        let frame = OrthonormalFrame3::from_units(axis, reference_direction)?;
                        let radii = [
                            PositiveLength::new(first_radius * record_scale)?,
                            PositiveLength::new(second_radius * record_scale)?,
                        ];
                        let (ellipse, shift) =
                            cadmpeg_ir::geometry::analytic::EllipseCurve::from_semiaxes(
                                center, frame, radii,
                            );
                        parameter_offset = shift;
                        Some(CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse)))
                    },
                ),
            LeafCurveEntity::Parabola => named_parameter(record, "PARABOLA", 1)
                .and_then(Value::reference)
                .and_then(|placement| placements.get(&placement).copied())
                .zip(named_parameter(record, "PARABOLA", 2).and_then(Value::number))
                .and_then(|((vertex, axis, major_direction), focal_distance)| {
                    let frame = OrthonormalFrame3::from_units(axis, major_direction)?;
                    let focal_distance = PositiveLength::new(focal_distance * record_scale)?;
                    Some(CurveGeometry::Solved(SolvedCurveGeometry::Parabola(
                        cadmpeg_ir::geometry::analytic::ParabolaCurve::new(
                            vertex,
                            frame,
                            focal_distance,
                        ),
                    )))
                }),
            LeafCurveEntity::Hyperbola => named_parameter(record, "HYPERBOLA", 1)
                .and_then(Value::reference)
                .and_then(|placement| placements.get(&placement).copied())
                .zip(named_parameter(record, "HYPERBOLA", 2).and_then(Value::number))
                .zip(named_parameter(record, "HYPERBOLA", 3).and_then(Value::number))
                .and_then(
                    |(((center, axis, major_direction), major_radius), minor_radius)| {
                        let frame = OrthonormalFrame3::from_units(axis, major_direction)?;
                        let major_radius = PositiveLength::new(major_radius * record_scale)?;
                        let minor_radius = PositiveLength::new(minor_radius * record_scale)?;
                        Some(CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(
                            cadmpeg_ir::geometry::analytic::HyperbolaCurve::new(
                                center,
                                frame,
                                major_radius,
                                minor_radius,
                            ),
                        )))
                    },
                ),
            LeafCurveEntity::Polyline => polyline(record, &points, &mut rejected)
                .map(SolvedCurveGeometry::Nurbs)
                .map(CurveGeometry::Solved),
            LeafCurveEntity::BSplineWithKnots
            | LeafCurveEntity::UniformCurve
            | LeafCurveEntity::QuasiUniformCurve
            | LeafCurveEntity::BezierCurve => {
                { nurbs_curve(id, record, &points, &mut losses, &mut rejected) }
                    .map(SolvedCurveGeometry::Nurbs)
                    .map(CurveGeometry::Solved)
            }
        };
        if let Some(geometry) = geometry {
            if parameter_offset != 0.0 {
                curve_parameter_offsets.insert(id, parameter_offset);
            }
            ir.geometry.curves.push(Curve::new(
                CurveId::from(ids::data(kind!("curve"), id)),
                geometry,
            ));
            typed.insert(id);
        } else {
            invalid_curves.insert(
                id,
                (
                    Cause::Unreadable,
                    StepLossCode::DecodeWarning.note(format!(
                        "{} #{id} has invalid geometry{}",
                        curve_kind.name(),
                        rejection(rejected)
                    )),
                ),
            );
        }
    }
    for (id, record) in exchange.entities("B_SPLINE_CURVE_WITH_KNOTS") {
        if record.partial("B_SPLINE_CURVE_WITH_KNOTS").is_none()
            || record.simple_name() == Some("B_SPLINE_CURVE_WITH_KNOTS")
            || plane_curve_records.contains(&id)
        {
            continue;
        }
        let mut rejected = None;
        if let Some(nurbs) = nurbs_curve(id, record, &points, &mut losses, &mut rejected) {
            ir.geometry.curves.push(Curve::new(
                CurveId::from(ids::data(kind!("curve"), id)),
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
            ));
            typed.insert(id);
        } else {
            invalid_curves.insert(
                id,
                (
                    Cause::Unreadable,
                    StepLossCode::DecodeWarning.note(format!(
                        "B_SPLINE_CURVE_WITH_KNOTS #{id} has invalid geometry{}",
                        rejection(rejected)
                    )),
                ),
            );
        }
    }

    let locally_refined =
        super::locally_refined::decode_carriers(exchange, &points, ir, &mut typed, &mut losses);
    invalid_curves.extend(locally_refined.invalid_curves);
    invalid_surfaces.extend(locally_refined.invalid_surfaces);
    let locally_refined_records = locally_refined.records;

    let mut carrier_index = CarrierIndex::from_ir(ir);
    let mut deferred = DeferredQueue::new(
        exchange
            .entities_any(&[
                "CURVE_REPLICA",
                "TRIMMED_CURVE",
                "COMPOSITE_CURVE",
                "BOUNDARY_CURVE",
                "OUTER_BOUNDARY_CURVE",
                "OFFSET_CURVE_3D",
            ])
            .filter(|(id, _)| !plane_curve_records.contains(id))
            .map(|(id, _)| id),
    );
    let mut past_nesting = HashSet::<u64>::new();
    while let Some(id) = deferred.pop() {
        if carrier_index.curves.contains_key(&id) {
            continue;
        }
        let Some(record) = exchange.records().get(id) else {
            continue;
        };
        if let Some(parent_reference_step) = record
            .partial("CURVE_REPLICA")
            .and_then(|_| named_parameter(record, "CURVE_REPLICA", 1))
            .and_then(Value::reference)
        {
            let Some(parent_step) = curve_carrier_record(parent_reference_step, exchange) else {
                continue;
            };
            let Some(operator_step) =
                named_parameter(record, "CURVE_REPLICA", 2).and_then(Value::reference)
            else {
                continue;
            };
            let Some(parent_index) = carrier_index.curves.get(&parent_step).copied() else {
                deferred.defer(parent_step, id);
                continue;
            };
            let Some(transform) = transformation_operators.get(&operator_step).copied() else {
                continue;
            };
            let Some(parent) = ir.geometry.curves.get(parent_index.0) else {
                continue;
            };
            let construction =
                ProceduralCurveId::from(ids::construction(kind!("curve_replica"), id));
            let geometry = if let Some(basis) = parent.geometry.solved() {
                let Ok(placed) =
                    cadmpeg_ir::geometry::PlacedCurve::try_new(Box::new(basis.clone()), transform)
                else {
                    losses.push(StepLossCode::DecodeWarning.note(format!(
                        "CURVE_REPLICA #{id} nests past the admitted inline basis depth"
                    )));
                    past_nesting.insert(id);
                    continue;
                };
                CurveGeometry::Solved(SolvedCurveGeometry::Transformed(placed))
            } else {
                CurveGeometry::Procedural {
                    construction: construction.clone(),
                    cache: None,
                }
            };
            let curve_index = CurveIndex(ir.geometry.curves.len());
            let curve = CurveId::from(ids::data(kind!("curve"), id));
            let procedural = ProceduralCurve::new(
                construction,
                ProceduralCurveDefinition::Replica {
                    source: CurveId::from(ids::data(kind!("curve"), parent_step)),
                    transform,
                },
            );
            ir.geometry.curves.push(Curve::new(curve.clone(), geometry));
            let _attached = procedural_admission.add(&mut ir.geometry, &curve, procedural)?;
            carrier_index.curves.insert(id, curve_index);
            if let Some(offset) = curve_parameter_offsets.get(&parent_step).copied() {
                curve_parameter_offsets.insert(id, offset);
            }
            if let Some(source) = curve_parameter_sources.get(&parent_step).copied() {
                curve_parameter_sources.insert(id, source);
            }
            typed.insert(id);
            typed.insert(operator_step);
            deferred.wake(id);
            continue;
        }
        if let Some(parameters) = entity_parameters(record, "TRIMMED_CURVE") {
            let Some((basis_reference_step, sense, master_representation)) =
                trimmed_curve_attributes(parameters)
            else {
                continue;
            };
            let Some(basis_step) = curve_carrier_record(basis_reference_step, exchange) else {
                continue;
            };
            if !carrier_index.curves.contains_key(&basis_step) {
                deferred.defer(basis_step, id);
                continue;
            }
            let curve = CurveId::from(ids::data(kind!("curve"), id));
            let basis = CurveId::from(ids::data(kind!("curve"), basis_step));
            let solved = |step: &u64| {
                let index = carrier_index.curves.get(step)?;
                ir.geometry.curves.get(index.0)?.geometry.solved()
            };
            let geometry = solved(&basis_step);
            let parameter_step = curve_parameter_sources
                .get(&basis_step)
                .unwrap_or(&basis_step);
            let Some(parameter_geometry) = solved(parameter_step) else {
                continue;
            };
            let parameter_offset = curve_parameter_offsets
                .get(&basis_step)
                .copied()
                .unwrap_or(0.0);
            let master_representation = master_representation.unwrap_or_else(|| {
                losses.push(StepLossCode::TrimSelectorAssumed.note(format!(
                    "TRIMMED_CURVE #{id} states no master_representation; it is read as .UNSPECIFIED."
                )));
                TrimMasterRepresentation::Unspecified
            });
            let (start, end) = {
                let mut trim_context = TrimParameterContext {
                    points: &points,
                    geometry,
                    parameter_scale: source_curve_parameter_scales.of(basis_step).unwrap_or(1.0),
                    parameter_offset,
                    tolerance: ir.tolerances.linear.get(),
                    master_representation,
                    record_id: id,
                    losses: &mut losses,
                    ctx,
                };
                (
                    match parameters.get(2) {
                        Some(value) => trim_parameter(value, &mut trim_context)?,
                        None => None,
                    },
                    match parameters.get(3) {
                        Some(value) => trim_parameter(value, &mut trim_context)?,
                        None => None,
                    },
                )
            };
            let Some((start, end)) = start.zip(end) else {
                continue;
            };
            let parameter_range =
                trimmed_curve_parameter_range(parameter_geometry, start, end, sense);
            let construction_id =
                ProceduralCurveId::from(ids::construction(kind!("trimmed_curve"), id));
            let mut local_cache = None;
            let procedural =
                match cadmpeg_ir::geometry::curve_payloads::SubsetCurveConstruction::try_new(
                    basis,
                    parameter_range,
                    sense,
                    None,
                )
                .and_then(|admitted_payload| {
                    local_cache =
                        geometry.and_then(|geometry| admitted_payload.local_cache(geometry));
                    let mut definition = ProceduralCurveDefinition::Subset(admitted_payload);
                    if local_cache.is_some() {
                        definition.set_legacy_cache(
                            cadmpeg_ir::geometry::legacy_cache::LegacyCache::new(
                                cadmpeg_ir::geometry::legacy_cache::FitTolerance::ZERO,
                            ),
                        )?;
                    }
                    Ok(ProceduralCurve::new(construction_id.clone(), definition))
                }) {
                    Ok(procedural) => procedural,
                    Err(error) => {
                        losses.push(
                            StepLossCode::DecodeWarning
                                .note(format!("TRIMMED_CURVE #{id}: {error}")),
                        );
                        continue;
                    }
                };
            let curve_index = CurveIndex(ir.geometry.curves.len());
            let geometry = match local_cache {
                Some(cache) => CurveGeometry::Solved(cache),
                None => CurveGeometry::Procedural {
                    construction: construction_id,
                    cache: None,
                },
            };
            ir.geometry.curves.push(Curve::new(curve.clone(), geometry));

            let _attached = procedural_admission.add(&mut ir.geometry, &curve, procedural)?;

            carrier_index.curves.insert(id, curve_index);
            typed.insert(id);
            deferred.wake(id);
            continue;
        }
        if composite_curve_parameters(record).is_some() {
            let mut missing = false;
            for dependency in composite_curve_dependencies(record, exchange) {
                if !carrier_index.curves.contains_key(&dependency) {
                    deferred.defer(dependency, id);
                    missing = true;
                }
            }
            if missing {
                continue;
            }
            let Some((segments, self_intersect)) =
                composite_curve(record, exchange, &carrier_index)
            else {
                continue;
            };
            let curve = CurveId::from(ids::data(kind!("curve"), id));
            for &(segment, _) in &segments {
                typed.insert(segment);
            }
            let mut model_segments = Vec::new();
            for (_, segment) in segments {
                model_segments.push(segment);
            }
            let segments =
                match cadmpeg_ir::geometry::CompositeCurveSegments::try_from(model_segments) {
                    Ok(segments) => segments,
                    Err(error) => {
                        losses.push(
                            StepLossCode::DecodeWarning
                                .note(format!("COMPOSITE_CURVE #{id}: {error}")),
                        );
                        continue;
                    }
                };
            let curve_index = CurveIndex(ir.geometry.curves.len());
            ir.geometry.curves.push(Curve::new(
                curve.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Composite {
                    segments,
                    self_intersect,
                }),
            ));
            carrier_index.curves.insert(id, curve_index);
            typed.insert(id);
            deferred.wake(id);
            continue;
        }
        let Some(parameters) = entity_parameters(record, "OFFSET_CURVE_3D") else {
            continue;
        };
        let source_reference_step = parameters.get(1).and_then(Value::reference);
        let source_step =
            source_reference_step.and_then(|source| curve_carrier_record(source, exchange));
        let source = source_step.map(|source| CurveId::from(ids::data(kind!("curve"), source)));
        let distance = parameters.get(2).and_then(Value::number);
        let self_intersect = parameters
            .get(3)
            .and_then(|value| logical_value(value).ok());
        let reference_direction = parameters
            .get(4)
            .and_then(Value::reference)
            .and_then(|direction| directions.get(&direction).copied());
        let Some((source, distance, self_intersect, reference_direction)) = source
            .zip(distance)
            .zip(self_intersect)
            .zip(reference_direction)
            .map(|(((source, distance), self_intersect), direction)| {
                (source, distance, self_intersect, direction)
            })
        else {
            continue;
        };
        let Some(source_step) = source_step else {
            continue;
        };
        if !carrier_index.curves.contains_key(&source_step) {
            deferred.defer(source_step, id);
            continue;
        }
        let curve = CurveId::from(ids::data(kind!("curve"), id));
        let curve_index = CurveIndex(ir.geometry.curves.len());
        let construction = ProceduralCurveId::from(ids::construction(kind!("offset_curve"), id));
        let mut definition =
            match cadmpeg_ir::geometry::curve_payloads::SpatialOffsetCurveConstruction::try_from_parts(
                source,
                distance * unit_scales.length([id]).get(),
                reference_direction,
                self_intersect,
            ) {
                Ok(admitted_payload) => ProceduralCurveDefinition::SpatialOffset(admitted_payload),
                Err(error) => {
                    losses.push(StepLossCode::DecodeWarning
                            .note(format!("curve construction #{id}: {error}")));
                    continue;
                }
            };
        let basis = carrier_index
            .curves
            .get(&source_step)
            .and_then(|index| ir.geometry.curves.get(index.0))
            .and_then(|source| source.geometry.solved());
        let offset = definition.plane_offset().zip(basis);
        let geometry = if let Some(solved) = offset.and_then(|(offset, basis)| offset.solve(basis))
        {
            CurveGeometry::Solved(solved)
        } else {
            let source = curve_parameter_sources.get(&source_step).copied();
            curve_parameter_sources.insert(id, source.unwrap_or(source_step));
            let linear = ir.tolerances.linear;
            let fit = offset
                .map(|(offset, basis)| offset_nurbs(ctx, &offset, basis, linear, &offset_fit_work))
                .transpose()?
                .flatten();
            if fit.is_none() && offset_fit_work.exhausted() {
                losses.push(StepLossCode::DecodeWarning.note(format!(
                    "OFFSET_CURVE_3D #{id} has no solved spline: the work limit for the offsets \
                     of the file is spent"
                )));
            }
            match fit {
                Some(OffsetFit { curve, error }) => {
                    definition.set_legacy_cache(LegacyCache::new(error))?;
                    CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve))
                }
                None => CurveGeometry::Procedural {
                    construction: construction.clone(),
                    cache: None,
                },
            }
        };
        let procedural = ProceduralCurve::new(construction, definition);
        ir.geometry.curves.push(Curve::new(curve.clone(), geometry));
        let _attached = procedural_admission.add(&mut ir.geometry, &curve, procedural)?;
        carrier_index.curves.insert(id, curve_index);
        if let Some(offset) = curve_parameter_offsets.get(&source_step).copied() {
            curve_parameter_offsets.insert(id, offset);
        }
        typed.insert(id);
        deferred.wake(id);
    }
    for (id, _) in exchange
        .entities("CURVE_REPLICA")
        .filter(|(id, _)| !plane_curve_records.contains(id))
    {
        if let std::collections::hash_map::Entry::Vacant(e) = carrier_index.curves.entry(id) {
            if !past_nesting.contains(&id) {
                losses.push(StepLossCode::DecodeWarning.note(format!(
                    "CURVE_REPLICA #{id} has invalid or unresolved parent/operator"
                )));
            }
            let curve_index = CurveIndex(ir.geometry.curves.len());
            ir.geometry.curves.push(Curve::new(
                CurveId::from(ids::data(kind!("curve"), id)),
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                    record: exchange
                        .records()
                        .get(id)
                        .map(|record| opaque_record_id(id, record))
                        .transpose()?,
                }),
            ));
            e.insert(curve_index);
        }
    }
    for (id, _) in exchange
        .entities("TRIMMED_CURVE")
        .filter(|(id, _)| !plane_curve_records.contains(id))
    {
        if !carrier_index.curves.contains_key(&id) {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "TRIMMED_CURVE #{id} has invalid or unresolved basis/trim selectors"
            )));
        }
    }
    for (id, record) in exchange
        .entities_any(&["COMPOSITE_CURVE", "BOUNDARY_CURVE", "OUTER_BOUNDARY_CURVE"])
        .filter(|(id, _)| !plane_curve_records.contains(id))
    {
        if !carrier_index.curves.contains_key(&id) {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "{} #{id} has invalid, cyclic, or unresolved segments",
                record.simple_name().unwrap_or("COMPOSITE_CURVE")
            )));
        }
    }
    for (id, _) in exchange
        .entities("OFFSET_CURVE_3D")
        .filter(|(id, _)| !plane_curve_records.contains(id))
    {
        if !carrier_index.curves.contains_key(&id) {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "OFFSET_CURVE_3D #{id} has invalid or unresolved basis parameters"
            )));
        }
    }
    for (id, _) in exchange
        .entities_any(&[
            "TRIMMED_CURVE",
            "COMPOSITE_CURVE",
            "BOUNDARY_CURVE",
            "OUTER_BOUNDARY_CURVE",
            "OFFSET_CURVE_3D",
        ])
        .filter(|(id, _)| !plane_curve_records.contains(id))
    {
        if let std::collections::hash_map::Entry::Vacant(e) = carrier_index.curves.entry(id) {
            let curve = CurveId::from(ids::data(kind!("curve"), id));
            let curve_index = CurveIndex(ir.geometry.curves.len());
            ir.geometry.curves.push(Curve::new(
                curve.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                    record: exchange
                        .records()
                        .get(id)
                        .map(|record| opaque_record_id(id, record))
                        .transpose()?,
                }),
            ));
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "retained unresolved deferred curve #{id} as an unknown carrier"
            )));
            e.insert(curve_index);
        }
    }
    for (id, record) in exchange.entities_any(&SURFACE_CURVE_NAMES) {
        let Some(basis) = surface_curve_basis(record) else {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "{} #{id} has no decoded 3D curve",
                record.simple_name().unwrap_or("SURFACE_CURVE")
            )));
            continue;
        };
        if carrier_index.curves.contains_key(&basis) {
            typed.insert(id);
        } else {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "{} #{id} has no decoded 3D curve",
                record.simple_name().unwrap_or("SURFACE_CURVE")
            )));
        }
    }

    for (id, record) in
        exchange.entities_any(&["SURFACE_OF_LINEAR_EXTRUSION", "SURFACE_OF_REVOLUTION"])
    {
        let (surface_type, definition) = match entity_type(
            record,
            &["SURFACE_OF_LINEAR_EXTRUSION", "SURFACE_OF_REVOLUTION"],
        ) {
            Some(surface_type @ "SURFACE_OF_LINEAR_EXTRUSION") => (surface_type,
                named_parameter(record, "SURFACE_OF_LINEAR_EXTRUSION", 1)
                    .and_then(Value::reference)
                    .filter(|curve| carrier_index.curves.contains_key(curve))
                    .map(|curve| CurveId::from(ids::data(kind!("curve"), curve)))
                    .zip(
                        named_parameter(record, "SURFACE_OF_LINEAR_EXTRUSION", 2)
                            .and_then(Value::reference)
                            .and_then(|vector| vectors.get(&vector).copied()),
                    )
                    .map(|(directrix, direction)| {
                        cadmpeg_ir::geometry::surface_payloads::LinearSweepSurfaceConstruction::try_new(
                            directrix, direction,
                        )
                        .map(ProceduralSurfaceDefinition::LinearSweep)
                    })
            ),
            Some(surface_type @ "SURFACE_OF_REVOLUTION") => (surface_type, named_parameter(record, "SURFACE_OF_REVOLUTION", 1)
                .and_then(Value::reference)
                .filter(|curve| carrier_index.curves.contains_key(curve))
                .map(|curve| CurveId::from(ids::data(kind!("curve"), curve)))
                .zip(
                    named_parameter(record, "SURFACE_OF_REVOLUTION", 2)
                        .and_then(Value::reference)
                        .and_then(|placement| placements.get(&placement).copied()),
                )
                .map(|(directrix, (axis_origin, axis_direction, _))| {
                    let construction =
                        cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction::from_parts(
                            directrix,
                            axis_origin,
                            axis_direction,
                        );
                    Ok(ProceduralSurfaceDefinition::AxisRevolution(construction))
                })),
            _ => continue,
        };
        let Some(definition) = definition else {
            invalid_surfaces.insert(
                id,
                (
                    Cause::Undecoded,
                    StepLossCode::DecodeWarning.note(format!(
                        "{surface_type} #{id} has an unresolved directrix, vector, or axis"
                    )),
                ),
            );
            continue;
        };
        let definition = match definition {
            Ok(definition) => definition,
            Err(error) => {
                invalid_surfaces.insert(
                    id,
                    (
                        Cause::Unreadable,
                        StepLossCode::DecodeWarning
                            .note(format!("procedural surface #{id}: {error}")),
                    ),
                );
                continue;
            }
        };
        let surface = SurfaceId::from(ids::data(kind!("surface"), id));
        ir.geometry.surfaces.push(Surface::new(
            surface.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        ));
        let _attached = procedural_admission.add(
            &mut ir.geometry,
            &surface,
            ProceduralSurface::new(
                ProceduralSurfaceId::from(ids::construction(kind!("swept_surface"), id)),
                definition,
                None,
            ),
        )?;
        typed.insert(id);
    }

    for (id, record) in exchange.entities_any(LeafSurfaceEntity::NAMES) {
        let Some(surface_kind) = LeafSurfaceEntity::of(record) else {
            continue;
        };
        let surface_type = surface_kind.name();
        if surface_kind == LeafSurfaceEntity::BSplineWithKnots && record.simple_name().is_none() {
            continue;
        }
        let record_scale = unit_scales.length([id]).get();
        let record_angle_scale = unit_scales.angle([id]).get();
        let placement = named_parameter(record, surface_type, 1)
            .and_then(Value::reference)
            .and_then(|placement| placements.get(&placement).copied());
        let mut rejected = None;
        let geometry = match surface_kind {
            LeafSurfaceEntity::Plane => placement.and_then(|(origin, normal, u_axis)| {
                let frame = OrthonormalFrame3::from_units(normal, u_axis)?;
                Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::new(origin, frame),
                )))
            }),
            LeafSurfaceEntity::Cylindrical => placement
                .zip(named_parameter(record, "CYLINDRICAL_SURFACE", 2).and_then(Value::number))
                .and_then(|((origin, axis, ref_direction), radius)| {
                    let frame = OrthonormalFrame3::from_units(axis, ref_direction)?;
                    let radius = PositiveLength::new(radius * record_scale)?;
                    Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                        cadmpeg_ir::geometry::analytic::CylinderSurface::new(origin, frame, radius),
                    )))
                }),
            // ISO 10303-42 `conical_surface` holds `semi_angle` in `(0, pi/2)`.
            // Every finite value comes through, because the IR cone uses the
            // chart STEP states and reproduces the surface the record names at
            // any slope. Each arm of this match refuses what its IR carrier
            // refuses and nothing more: the cone radius stops at
            // `NonNegativeLength`, which is the entity's own `radius >= 0`, and
            // the toroidal arm below serves `TOROIDAL_SURFACE` and
            // `DEGENERATE_TOROIDAL_SURFACE` without separating their radius
            // rules. A refused carrier withholds the one surface with a
            // `DecodeWarning` note and leaves the rest of the decode standing.
            LeafSurfaceEntity::Conical => placement
                .zip(named_parameter(record, "CONICAL_SURFACE", 2).and_then(Value::number))
                .zip(named_parameter(record, "CONICAL_SURFACE", 3).and_then(Value::number))
                .and_then(|(((origin, axis, ref_direction), radius), half_angle)| {
                    let frame = OrthonormalFrame3::from_units(axis, ref_direction)?;
                    let radius = NonNegativeLength::new(radius * record_scale)?;
                    let half_angle = Angle::new(half_angle * record_angle_scale)?;
                    Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
                        cadmpeg_ir::geometry::analytic::ConeSurface::new(
                            origin,
                            frame,
                            radius,
                            PositiveReal::ONE,
                            half_angle,
                        ),
                    )))
                }),
            LeafSurfaceEntity::Spherical => placement
                .zip(named_parameter(record, "SPHERICAL_SURFACE", 2).and_then(Value::number))
                .and_then(|((center, axis, ref_direction), radius)| {
                    let frame = OrthonormalFrame3::from_units(axis, ref_direction)?;
                    let radius = NonZeroLength::new(radius * record_scale)?;
                    Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
                        cadmpeg_ir::geometry::analytic::SphereSurface::new(center, frame, radius),
                    )))
                }),
            LeafSurfaceEntity::Toroidal | LeafSurfaceEntity::DegenerateToroidal => placement
                .zip(named_parameter(record, surface_type, 2).and_then(Value::number))
                .zip(named_parameter(record, surface_type, 3).and_then(Value::number))
                .and_then(
                    |(((center, axis, ref_direction), major_radius), minor_radius)| {
                        let frame = OrthonormalFrame3::from_units(axis, ref_direction)?;
                        // A negative major radius names the torus of its
                        // magnitude at `(u + π, π - v)`; topology reverses
                        // the faces on it.
                        let major_radius = if surface_type == "TOROIDAL_SURFACE" {
                            major_radius.abs()
                        } else {
                            major_radius
                        };
                        let major_radius = PositiveLength::new(major_radius * record_scale)?;
                        let minor_radius = NonZeroLength::new(minor_radius * record_scale)?;
                        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
                            cadmpeg_ir::geometry::analytic::TorusSurface::new(
                                center,
                                frame,
                                major_radius,
                                minor_radius,
                            ),
                        )))
                    },
                ),
            LeafSurfaceEntity::BSplineWithKnots
            | LeafSurfaceEntity::UniformSurface
            | LeafSurfaceEntity::QuasiUniformSurface
            | LeafSurfaceEntity::BezierSurface => {
                { nurbs_surface(id, record, &points, &mut losses, &mut rejected) }
                    .map(SolvedSurfaceGeometry::Nurbs)
                    .map(SurfaceGeometry::Solved)
            }
        };
        if let Some(geometry) = geometry {
            ir.geometry.surfaces.push(Surface::new(
                SurfaceId::from(ids::data(kind!("surface"), id)),
                geometry,
            ));
            typed.insert(id);
        } else {
            invalid_surfaces.insert(
                id,
                (
                    Cause::Unreadable,
                    StepLossCode::DecodeWarning.note(format!(
                        "{surface_type} #{id} has invalid geometry{}",
                        rejection(rejected)
                    )),
                ),
            );
        }
    }
    for (id, record) in exchange.entities("B_SPLINE_SURFACE_WITH_KNOTS") {
        if record.partial("B_SPLINE_SURFACE_WITH_KNOTS").is_none()
            || record.simple_name() == Some("B_SPLINE_SURFACE_WITH_KNOTS")
        {
            continue;
        }
        let mut rejected = None;
        if let Some(nurbs) = nurbs_surface(id, record, &points, &mut losses, &mut rejected) {
            ir.geometry.surfaces.push(Surface::new(
                SurfaceId::from(ids::data(kind!("surface"), id)),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
            ));
            typed.insert(id);
        } else {
            invalid_surfaces.insert(
                id,
                (
                    Cause::Unreadable,
                    StepLossCode::DecodeWarning.note(format!(
                        "B_SPLINE_SURFACE_WITH_KNOTS #{id} has invalid geometry{}",
                        rejection(rejected)
                    )),
                ),
            );
        }
    }

    carrier_index.refresh_surfaces(ir);
    let mut deferred_surfaces = DeferredQueue::new(
        exchange
            .entities_any(&[
                "CURVE_BOUNDED_SURFACE",
                "OFFSET_SURFACE",
                "RECTANGULAR_TRIMMED_SURFACE",
                "SURFACE_REPLICA",
            ])
            .map(|(id, _)| id),
    );
    let mut scales_lookup = SurfaceScaleIndex::default();
    while let Some(id) = deferred_surfaces.pop() {
        if carrier_index.surfaces.contains_key(&id) {
            continue;
        }
        let Some(record) = exchange.records().get(id) else {
            continue;
        };
        let resolved = if record.partial("RECTANGULAR_TRIMMED_SURFACE").is_some() {
            let Some(parameters) = entity_parameters(record, "RECTANGULAR_TRIMMED_SURFACE") else {
                continue;
            };
            let record_scale = unit_scales.length([id]).get();
            let record_angle_scale = unit_scales.angle([id]).get();
            let Some(support_step) = parameters.get(1).and_then(Value::reference) else {
                continue;
            };
            let Some(mut parameter_ranges) = parameters
                .get(2)
                .and_then(Value::number)
                .zip(parameters.get(3).and_then(Value::number))
                .zip(
                    parameters
                        .get(4)
                        .and_then(Value::number)
                        .zip(parameters.get(5).and_then(Value::number)),
                )
                .map(|((u1, u2), (v1, v2))| [[u1, u2], [v1, v2]])
            else {
                continue;
            };
            let Some((u_sense, v_sense)) = parameters
                .get(6)
                .and_then(Value::logical)
                .zip(parameters.get(7).and_then(Value::logical))
            else {
                continue;
            };
            if !parameter_ranges
                .iter()
                .flatten()
                .all(|parameter| parameter.is_finite())
                || parameter_ranges[0][0] == parameter_ranges[0][1]
                || parameter_ranges[1][0] == parameter_ranges[1][1]
            {
                continue;
            }
            let Some(geometry) = carrier_index
                .surfaces
                .get(&support_step)
                .and_then(|index| ir.geometry.surfaces.get(index.0))
                .map(|surface| &surface.geometry)
            else {
                deferred_surfaces.defer(support_step, id);
                continue;
            };
            let solved_geometry = geometry.solved();
            let Some(parameter_scales) = procedural_surface_parameter_scales(
                &mut SurfaceScaleLookup {
                    ir,
                    index: &mut scales_lookup,
                },
                &SurfaceId::from(ids::data(kind!("surface"), support_step)),
                geometry,
                record_scale,
                record_angle_scale,
                &source_curve_parameter_scales,
                ctx,
            )?
            else {
                losses.push(StepLossCode::DecodeWarning.note(format!(
                    "RECTANGULAR_TRIMMED_SURFACE #{id} has no established support parameterization"
                )));
                continue;
            };
            for (range, parameter_scale) in parameter_ranges.iter_mut().zip(parameter_scales) {
                range[0] *= parameter_scale;
                range[1] *= parameter_scale;
            }
            for ((range, sense), domain) in parameter_ranges
                .iter_mut()
                .zip([u_sense, v_sense])
                .zip(solved_geometry.map_or([None, None], SolvedSurfaceGeometry::periodic_domains))
            {
                if let Some(domain) = domain {
                    if sense && range[1] < range[0] {
                        range[1] = shift_periodic_parameter(range[1], domain);
                    } else if !sense && range[0] < range[1] {
                        range[0] = shift_periodic_parameter(range[0], domain);
                    }
                }
            }
            let [[u_start, u_end], [v_start, v_end]] = parameter_ranges;
            let [Some(u_start), Some(u_end), Some(v_start), Some(v_end)] = [
                FiniteReal::new(u_start),
                FiniteReal::new(u_end),
                FiniteReal::new(v_start),
                FiniteReal::new(v_end),
            ] else {
                continue;
            };
            let parameter_ranges = [[u_start, u_end], [v_start, v_end]];
            let surface = SurfaceId::from(ids::data(kind!("surface"), id));
            let construction = match (|| {
                let ranges = parameter_ranges.map(|range| {
                    DirectedParameterRange::from_finite_endpoints(range).map_err(|_| {
                        ProceduralGeometryError::Payload(
                            "surface subset ranges are not finite and non-zero",
                        )
                    })
                });
                let [u_range, v_range] = ranges;
                Ok::<_, ProceduralGeometryError>(
                    cadmpeg_ir::geometry::surface_payloads::SubsetSurfaceConstruction::from_parts(
                        SurfaceId::from(ids::data(kind!("surface"), support_step)),
                        [u_range?, v_range?],
                        Some(u_sense),
                        Some(v_sense),
                        None,
                    ),
                )
            })()
            .map(|admitted_payload| {
                ProceduralSurface::new(
                    ProceduralSurfaceId::from(ids::construction(
                        kind!("rectangular_trimmed_surface"),
                        id,
                    )),
                    ProceduralSurfaceDefinition::Subset(admitted_payload),
                    None,
                )
            }) {
                Ok(surface) => surface,
                Err(error) => {
                    losses.push(
                        StepLossCode::DecodeWarning
                            .note(format!("procedural surface #{id}: {error}")),
                    );
                    continue;
                }
            };
            let surface_index = ir.geometry.surfaces.len();
            ir.geometry.surfaces.push(Surface::new(
                surface.clone(),
                SurfaceGeometry::Solved(copied_surface(solved_geometry)),
            ));
            let _attached = procedural_admission.add(&mut ir.geometry, &surface, construction)?;
            carrier_index
                .surfaces
                .insert(id, SurfaceIndex(surface_index));
            typed.insert(id);
            true
        } else if record.partial("CURVE_BOUNDED_SURFACE").is_some() {
            let surface = SurfaceId::from(ids::data(kind!("surface"), id));
            let Some(parameters) = entity_parameters(record, "CURVE_BOUNDED_SURFACE") else {
                continue;
            };
            let Some(support_step) = parameters.get(1).and_then(Value::reference) else {
                continue;
            };
            let Some(support_index) = carrier_index.surfaces.get(&support_step).copied() else {
                deferred_surfaces.defer(support_step, id);
                continue;
            };
            let support = SurfaceId::from(ids::data(kind!("surface"), support_step));
            let boundary_steps = parameters
                .get(2)
                .and_then(Value::list)
                .filter(|values| values.iter().all(|value| value.reference().is_some()));
            let mut boundaries = boundary_steps.map(|_| Vec::new());
            if let (Some(values), Some(boundaries)) = (boundary_steps, boundaries.as_mut()) {
                for boundary in values.iter().filter_map(Value::reference) {
                    boundaries.push(CurveId::from(ids::data(kind!("curve"), boundary)));
                }
            }
            let mut boundary_pcurve_set = BTreeSet::new();
            for pcurve in boundary_steps
                .into_iter()
                .flatten()
                .filter_map(Value::reference)
                .flat_map(|boundary| boundary_pcurve_steps(boundary, support_step, exchange))
            {
                boundary_pcurve_set.insert(PcurveId::from(ids::data(kind!("pcurve"), pcurve)));
            }
            let mut boundary_pcurves = Vec::new();
            for pcurve in boundary_pcurve_set {
                boundary_pcurves.push(pcurve);
            }
            let implicit_outer = parameters.get(3).and_then(Value::logical);
            let Some(support_surface) = ir.geometry.surfaces.get(support_index.0) else {
                continue;
            };
            let Some((boundaries, implicit_outer)) =
                boundaries.zip(implicit_outer).filter(|(boundaries, _)| {
                    !boundaries.is_empty()
                        && boundaries.iter().all(|curve| {
                            step_instance_id(curve.as_str())
                                .is_some_and(|id| carrier_index.curves.contains_key(&id))
                        })
                })
            else {
                continue;
            };
            let surface_index = SurfaceIndex(ir.geometry.surfaces.len());
            let geometry =
                SurfaceGeometry::Solved(copied_surface(support_surface.geometry.solved()));
            ir.geometry
                .surfaces
                .push(Surface::new(surface.clone(), geometry));
            let _attached = procedural_admission.add(
                &mut ir.geometry,
                &surface,
                ProceduralSurface::new(
                    ProceduralSurfaceId::from(ids::construction(
                        kind!("curve_bounded_surface"),
                        id,
                    )),
                    ProceduralSurfaceDefinition::CurveBounded {
                        support,
                        boundaries,
                        boundary_pcurves,
                        implicit_outer,
                    },
                    None,
                ),
            )?;
            carrier_index.surfaces.insert(id, surface_index);
            typed.insert(id);
            true
        } else if record.partial("OFFSET_SURFACE").is_some() {
            let surface = SurfaceId::from(ids::data(kind!("surface"), id));
            let Some(parameters) = entity_parameters(record, "OFFSET_SURFACE") else {
                continue;
            };
            let record_scale = unit_scales.length([id]).get();
            let Some(support_step) = parameters.get(1).and_then(Value::reference) else {
                continue;
            };
            if !carrier_index.surfaces.contains_key(&support_step) {
                deferred_surfaces.defer(support_step, id);
                continue;
            }
            let support = SurfaceId::from(ids::data(kind!("surface"), support_step));
            let distance = parameters.get(2).and_then(Value::number);
            let self_intersect = parameters
                .get(3)
                .and_then(|value| logical_value(value).ok());
            let Some((distance, self_intersect)) = distance.zip(self_intersect) else {
                continue;
            };
            let construction = match cadmpeg_ir::geometry::surface_payloads::ParallelOffsetSurfaceConstruction::try_new(support, distance * record_scale, self_intersect).map(|admitted_payload| ProceduralSurface::new(
                    ProceduralSurfaceId::from(ids::construction(kind!("offset_surface"), id)),
                    ProceduralSurfaceDefinition::ParallelOffset(admitted_payload),
                    None,
                )) {
                    Ok(surface) => surface,
                    Err(error) => {
                        losses.push(StepLossCode::DecodeWarning.note(format!("procedural surface #{id}: {error}")));
                        continue;
                    }
                };
            let surface_index = SurfaceIndex(ir.geometry.surfaces.len());
            ir.geometry.surfaces.push(Surface::new(
                surface.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
            ));
            let _attached = procedural_admission.add(&mut ir.geometry, &surface, construction)?;
            carrier_index.surfaces.insert(id, surface_index);
            typed.insert(id);
            true
        } else if record.partial("SURFACE_REPLICA").is_some() {
            let Some(parent_step) =
                named_parameter(record, "SURFACE_REPLICA", 1).and_then(Value::reference)
            else {
                continue;
            };
            let Some(operator_step) =
                named_parameter(record, "SURFACE_REPLICA", 2).and_then(Value::reference)
            else {
                continue;
            };
            let Some(parent_index) = carrier_index.surfaces.get(&parent_step).copied() else {
                deferred_surfaces.defer(parent_step, id);
                continue;
            };
            let Some(transform) = transformation_operators.get(&operator_step).copied() else {
                continue;
            };
            let Some(parent) = ir.geometry.surfaces.get(parent_index.0) else {
                continue;
            };
            let geometry = match parent.geometry.solved() {
                Some(basis) => {
                    let Ok(placed) = cadmpeg_ir::geometry::PlacedSurface::try_new(
                        Box::new(basis.clone()),
                        transform,
                    ) else {
                        losses.push(StepLossCode::DecodeWarning.note(format!(
                            "SURFACE_REPLICA #{id} nests past the admitted inline basis depth"
                        )));
                        past_nesting.insert(id);
                        continue;
                    };
                    SolvedSurfaceGeometry::Transformed(placed)
                }
                None => SolvedSurfaceGeometry::Unknown { record: None },
            };
            let surface = SurfaceId::from(ids::data(kind!("surface"), id));
            let surface_index = SurfaceIndex(ir.geometry.surfaces.len());
            ir.geometry.surfaces.push(Surface::new(
                surface.clone(),
                SurfaceGeometry::Solved(geometry),
            ));
            let _attached = procedural_admission.add(
                &mut ir.geometry,
                &surface,
                ProceduralSurface::new(
                    ProceduralSurfaceId::from(ids::construction(kind!("surface_replica"), id)),
                    ProceduralSurfaceDefinition::Replica {
                        source: SurfaceId::from(ids::data(kind!("surface"), parent_step)),
                        transform,
                    },
                    None,
                ),
            )?;
            carrier_index.surfaces.insert(id, surface_index);
            typed.insert(id);
            typed.insert(operator_step);
            true
        } else {
            false
        };
        if resolved {
            deferred_surfaces.wake(id);
        }
    }
    for (id, _) in exchange.entities("SURFACE_REPLICA") {
        if let std::collections::hash_map::Entry::Vacant(e) = carrier_index.surfaces.entry(id) {
            if !past_nesting.contains(&id) {
                losses.push(StepLossCode::DecodeWarning.note(format!(
                    "SURFACE_REPLICA #{id} has invalid or unresolved parent/operator"
                )));
            }
            let surface_index = SurfaceIndex(ir.geometry.surfaces.len());
            ir.geometry.surfaces.push(Surface::new(
                SurfaceId::from(ids::data(kind!("surface"), id)),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: exchange
                        .records()
                        .get(id)
                        .map(|record| opaque_record_id(id, record))
                        .transpose()?,
                }),
            ));
            e.insert(surface_index);
        }
    }
    for (id, _) in exchange.entities("RECTANGULAR_TRIMMED_SURFACE") {
        if !carrier_index.surfaces.contains_key(&id) {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "RECTANGULAR_TRIMMED_SURFACE #{id} has invalid or unresolved basis/trim selectors"
            )));
        }
    }
    for (id, _) in exchange.entities("CURVE_BOUNDED_SURFACE") {
        if !carrier_index.surfaces.contains_key(&id) {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "CURVE_BOUNDED_SURFACE #{id} has invalid or unresolved support/boundaries"
            )));
        }
    }
    for (id, _) in exchange.entities("OFFSET_SURFACE") {
        if !carrier_index.surfaces.contains_key(&id) {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "OFFSET_SURFACE #{id} has invalid or unresolved support parameters"
            )));
        }
    }

    for record in exchange.entities("EDGE_CURVE").map(|(_, record)| record) {
        let Some(curve_step) = edge_curve_geometry_reference(record)
            .and_then(|curve| curve_carrier_record(curve, exchange))
        else {
            continue;
        };
        if let std::collections::hash_map::Entry::Vacant(e) = carrier_index.curves.entry(curve_step)
        {
            let curve_index = CurveIndex(ir.geometry.curves.len());
            ir.geometry.curves.push(Curve::new(
                CurveId::from(ids::data(kind!("curve"), curve_step)),
                CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
                    record: exchange
                        .records()
                        .get(curve_step)
                        .map(|record| opaque_record_id(curve_step, record))
                        .transpose()?,
                }),
            ));
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "retained undecoded topology curve #{curve_step} as an unknown carrier"
            )));
            e.insert(curve_index);
        }
    }
    for (id, _) in exchange.entities_any(&[
        "CURVE_BOUNDED_SURFACE",
        "OFFSET_SURFACE",
        "RECTANGULAR_TRIMMED_SURFACE",
    ]) {
        let surface = SurfaceId::from(ids::data(kind!("surface"), id));
        if let std::collections::hash_map::Entry::Vacant(e) = carrier_index.surfaces.entry(id) {
            let surface_index = SurfaceIndex(ir.geometry.surfaces.len());
            ir.geometry.surfaces.push(Surface::new(
                surface,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: exchange
                        .records()
                        .get(id)
                        .map(|record| opaque_record_id(id, record))
                        .transpose()?,
                }),
            ));
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "retained unresolved deferred surface #{id} as an unknown carrier"
            )));
            e.insert(surface_index);
        }
    }
    for (&face_id, face) in exchange.records() {
        if !face
            .partials
            .iter()
            .any(|partial| matches!(partial.name.as_str(), "ADVANCED_FACE" | "FACE_SURFACE"))
        {
            continue;
        }
        let Some(surface_step) = face_surface_reference(face) else {
            continue;
        };
        if let std::collections::hash_map::Entry::Vacant(e) =
            carrier_index.surfaces.entry(surface_step)
        {
            let surface_index = SurfaceIndex(ir.geometry.surfaces.len());
            ir.geometry.surfaces.push(Surface::new(
                SurfaceId::from(ids::data(kind!("surface"), surface_step)),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: exchange
                        .records()
                        .get(surface_step)
                        .map(|record| opaque_record_id(surface_step, record))
                        .transpose()?,
                }),
            ));
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "retained undecoded face surface #{surface_step} from face #{face_id} as an unknown carrier"
            )));
            e.insert(surface_index);
        }
    }
    let planar = |reference: &u64| {
        points2.contains_key(reference)
            || directions2.contains_key(reference)
            || vectors2.contains_key(reference)
            || placements2.contains_key(reference)
    };
    let mut settle = |id: u64, cause: Cause, why: LossNote, retained: bool| {
        if retained {
            losses.push(why);
            return Ok(());
        }
        let Some(record) = exchange.records().get(id) else {
            return Ok(());
        };
        if !super::drop_with_lost_reference(exchange, id, record, ctx)? {
            let cause = if direct_references(record).iter().any(planar) {
                Cause::Undecoded
            } else {
                cause
            };
            exchange.lost().give_up_for(id, cause, &why);
        }
        Ok::<_, CodecError>(())
    };
    for (id, (cause, why)) in invalid_curves {
        settle(id, cause, why, carrier_index.curves.contains_key(&id))?;
    }
    for (id, (cause, why)) in invalid_surfaces {
        settle(id, cause, why, carrier_index.surfaces.contains_key(&id))?;
    }
    let mut surface_parameter_scales = BTreeMap::new();
    let mut lookup = SurfaceScaleLookup {
        ir,
        index: &mut SurfaceScaleIndex::default(),
    };
    for surface in &ir.geometry.surfaces {
        let Some(id) = step_instance_id(surface.id.as_str()) else {
            continue;
        };
        if let Some(scales) = procedural_surface_parameter_scales(
            &mut lookup,
            &surface.id,
            &surface.geometry,
            unit_scales.length([id]).get(),
            unit_scales.angle([id]).get(),
            &source_curve_parameter_scales,
            ctx,
        )? {
            surface_parameter_scales.insert(id, scales);
        }
    }
    for (id, record) in exchange.entities("PCURVE") {
        if record.partial("PCURVE").is_none() {
            continue;
        }
        let surface_step = named_parameter(record, "PCURVE", 1).and_then(Value::reference);
        let representation = named_parameter(record, "PCURVE", 2)
            .and_then(Value::reference)
            .and_then(|representation| exchange.records().get(representation));
        let curve_steps = representation
            .and_then(super::representation::items)
            .into_iter()
            .flatten();
        let mut decoded = None;
        let mut decoded_count: usize = 0;
        for curve in curve_steps {
            if let Some(geometry) = pcurve_geometries.get(&curve) {
                decoded = Some((curve, geometry));
                decoded_count = decoded_count
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("PCURVE item count overflows usize"))?;
            }
        }
        let decoded = if decoded_count == 1 { decoded } else { None };
        let Some((curve_step, (geometry, geometry_records))) = surface_step
            .filter(|surface| carrier_index.surfaces.contains_key(surface))
            .and(decoded)
        else {
            exchange.lost().give_up_for(
                id,
                Cause::Undecoded,
                &StepLossCode::DecodeWarning
                    .note(format!("PCURVE #{id} has no decoded surface or 2D curve")),
            );
            continue;
        };
        let Some(scales) = surface_step.and_then(|surface| surface_parameter_scales.get(&surface))
        else {
            exchange.lost().give_up_for(
                id,
                Cause::Undecoded,
                &StepLossCode::DecodeWarning.note(format!(
                    "PCURVE #{id} has no established owning surface parameterization"
                )),
            );
            continue;
        };
        let geometry = geometry.clone();
        let Ok(geometry) = geometry.scaled_coordinates_owned(ctx, *scales)? else {
            exchange.lost().give_up_for(
                id,
                Cause::Undecoded,
                &StepLossCode::DecodeWarning.note(format!(
                    "PCURVE #{id} has a 2D carrier that cannot be scaled into the owning surface parameter units"
                )),
            );
            continue;
        };
        ir.geometry.pcurves.push(Pcurve {
            id: PcurveId::from(ids::data(kind!("pcurve"), id)),
            geometry,
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::default(),
        });
        typed.insert(id);
        if let Some(representation) =
            named_parameter(record, "PCURVE", 2).and_then(Value::reference)
        {
            typed.insert(representation);
        }
        typed.insert(curve_step);
        for &record in geometry_records {
            typed.insert(record);
        }
    }

    let mut decoded_pcurve_steps = BTreeSet::new();
    for pcurve in &ir.geometry.pcurves {
        if let Some(id) = step_instance_id(pcurve.id.as_str()) {
            decoded_pcurve_steps.insert(id);
        }
    }
    for surface in &mut ir.geometry.procedural_surfaces {
        surface.edit_definition(|definition| {
            let ProceduralSurfaceDefinition::CurveBounded {
                boundary_pcurves, ..
            } = definition
            else {
                return;
            };
            boundary_pcurves.retain(|pcurve| {
                step_instance_id(pcurve.as_str())
                    .is_some_and(|id| decoded_pcurve_steps.contains(&id))
            });
        });
    }

    for (id, record) in exchange.entities("TOROIDAL_SURFACE") {
        if !reversed_torus_record(record)
            || !named_parameter(record, "TOROIDAL_SURFACE", 2)
                .and_then(Value::number)
                .zip(named_parameter(record, "TOROIDAL_SURFACE", 3).and_then(Value::number))
                .is_some_and(|(major, minor)| major.abs() < minor.abs())
            || !carrier_index.surfaces.contains_key(&id)
        {
            continue;
        }
        let surface = SurfaceId::from(ids::data(kind!("surface"), id));
        let _attached = procedural_admission.add(
            &mut ir.geometry,
            &surface,
            ProceduralSurface::new(
                ProceduralSurfaceId::from(ids::construction(kind!("degenerate_torus"), id)),
                ProceduralSurfaceDefinition::DegenerateTorus {
                    select_outer: false,
                },
                None,
            ),
        )?;
    }

    for (id, record) in exchange.entities("DEGENERATE_TOROIDAL_SURFACE") {
        let Some(select_outer) = named_parameter(record, "DEGENERATE_TOROIDAL_SURFACE", 4)
            .and_then(|value| logical_value(value).ok().flatten())
        else {
            if carrier_index.surfaces.contains_key(&id) {
                losses.push(StepLossCode::DecodeWarning.note(format!(
                    "DEGENERATE_TOROIDAL_SURFACE #{id} has invalid sheet selection"
                )));
            }
            continue;
        };
        let surface = SurfaceId::from(ids::data(kind!("surface"), id));
        if !carrier_index.surfaces.contains_key(&id) {
            continue;
        }
        let _attached = procedural_admission.add(
            &mut ir.geometry,
            &surface,
            ProceduralSurface::new(
                ProceduralSurfaceId::from(ids::construction(kind!("degenerate_torus"), id)),
                ProceduralSurfaceDefinition::DegenerateTorus { select_outer },
                None,
            ),
        )?;
    }

    for (&id, record) in exchange.records() {
        if is_unit_record(record)
            || is_representation_context_record(record)
            || record.has_any_partial(&[
                "MEASURE_WITH_UNIT",
                "LENGTH_MEASURE_WITH_UNIT",
                "PLANE_ANGLE_MEASURE_WITH_UNIT",
                "UNCERTAINTY_MEASURE_WITH_UNIT",
                "SHAPE_REPRESENTATION",
            ])
        {
            typed.insert(id);
        }
    }
    typed.extend(units::redundant_exponents(exchange));
    losses.extend(source_curve_parameter_scales.into_losses());
    Ok((
        StageOutcome {
            value: GeometryData {
                points,
                directions,
                vectors,
                placements,
                transformation_operators,
                units: unit_scales,
                length_unit_record,
                locally_refined: locally_refined_records,
                uncertainties,
                unplaced_curve_sets,
            },
            claims: typed,
            losses,
            notes: Vec::new(),
        },
        carrier_index,
    ))
}

fn decode_tessellated_curve_sets(
    exchange: &Exchange,
    unit_scales: &UnitScales,
    placements: &BTreeMap<u64, (FinitePoint3, UnitVector3, UnitVector3)>,
    ir: &mut CadIr,
    typed: &mut Claims,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<BTreeSet<u64>, CodecError> {
    let mut containers = TessellatedContainers::of(exchange, placements);
    let mut unplaced = BTreeSet::new();
    for (&id, record) in exchange.records() {
        if record.partial("TESSELLATED_CURVE_SET").is_none() {
            continue;
        }
        let placement = match containers.placements(id, ctx)?[..] {
            [Some(placement)] => placement,
            [None] => {
                unplaced.insert(id);
                losses.push(StepLossCode::TessellationPlacementUnresolved.note(format!(
                    "tessellated curve set #{id} is repositioned by no valid AXIS2_PLACEMENT_3D; its curves stay in the coordinates of the set, and no presentation holds them"
                )));
                Transform::identity()
            }
            _ => {
                unplaced.insert(id);
                losses.push(StepLossCode::TessellationPlacementAmbiguous.note(format!(
                    "tessellated curve set #{id} has distinct repositioning placements; its curves stay in the coordinates of the set, and no presentation holds them"
                )));
                Transform::identity()
            }
        };
        let Some(coordinates_id) =
            tessellated_curve_parameter(record, 0).and_then(ValueExt::reference)
        else {
            exchange.lost().give_up_for(
                id,
                Cause::Unreadable,
                &StepLossCode::DecodeWarning.note(format!(
                    "TESSELLATED_CURVE_SET #{id} has no COORDINATES_LIST reference"
                )),
            );
            continue;
        };
        let Some(coordinates_record) = exchange.records().get(coordinates_id) else {
            exchange.lost().give_up_for(
                id,
                Cause::Unreadable,
                &StepLossCode::DecodeWarning.note(format!(
                    "TESSELLATED_CURVE_SET #{id} references missing COORDINATES_LIST #{coordinates_id}"
                )),
            );
            continue;
        };
        let scale = unit_scales.length([coordinates_id]).get();
        let Some(vertices) = coordinate_rows(coordinates_record, scale) else {
            exchange.lost().give_up_for(
                id,
                Cause::Unreadable,
                &StepLossCode::DecodeWarning.note(format!(
                    "TESSELLATED_CURVE_SET #{id} has invalid COORDINATES_LIST #{coordinates_id}"
                )),
            );
            continue;
        };
        let Some(strips) =
            tessellated_line_strips(tessellated_curve_parameter(record, 1), vertices.len())
        else {
            exchange.lost().give_up_for(
                id,
                Cause::Unreadable,
                &StepLossCode::DecodeWarning.note(format!(
                    "TESSELLATED_CURVE_SET #{id} has invalid line strips"
                )),
            );
            continue;
        };
        let source_name = super::decode_metadata_name(
            exchange,
            record,
            id,
            &[],
            "tessellated curve name",
            losses,
        );
        for (strip_index, indices) in strips.into_iter().enumerate() {
            let curve_key = if strip_index == 0 {
                IdentityKey::from(id)
            } else {
                IdentityKey::from(id)
                    .dash(key_word!("strip"))
                    .dash(strip_index)
            };
            let Some(points) = indices
                .into_iter()
                .map(|index| placement.apply_point(vertices[index].get()))
                .collect::<Option<Vec<_>>>()
            else {
                losses.push(StepLossCode::DecodeWarning.note(format!(
                    "TESSELLATED_CURVE_SET #{id} strip {strip_index} placed vertex contains a non-finite coordinate; strip omitted"
                )));
                continue;
            };
            let Ok(points) = points.try_into() else {
                continue;
            };
            let Some(polyline) = PolylineCurve::from_checked_samples(
                PolylineSamples::Unparameterized { points },
                None,
            )
            .ok() else {
                continue;
            };
            let curve_id = CurveId::from(ids::data(kind!("curve"), curve_key));
            ir.geometry.curves.push(Curve {
                source_object: Some(super::step_source_association(id)),
                ..Curve::new(
                    curve_id.clone(),
                    CurveGeometry::Solved(SolvedCurveGeometry::Polyline(polyline)),
                )
            });
            if let Some(name) = &source_name {
                push_name_attribute(ir, NamedCarrier::Curve(curve_id), name.clone());
            }
        }
        for source_id in [id, coordinates_id] {
            typed.insert(source_id);
        }
    }
    Ok(unplaced)
}

// resource-cap: MAX_REPOSITIONED_PLACEMENTS = 4
pub(super) const MAX_REPOSITIONED_PLACEMENTS: usize = 64;

struct TessellatedContainers<'a> {
    exchange: &'a Exchange,
    placements: &'a BTreeMap<u64, (FinitePoint3, UnitVector3, UnitVector3)>,
    of: BTreeMap<u64, Vec<u64>>,
    found: BTreeMap<u64, Vec<Option<Transform>>>,
}

impl<'a> TessellatedContainers<'a> {
    fn of(
        exchange: &'a Exchange,
        placements: &'a BTreeMap<u64, (FinitePoint3, UnitVector3, UnitVector3)>,
    ) -> Self {
        let mut of = BTreeMap::<u64, Vec<u64>>::new();
        for (id, record) in exchange.entities_any(&[
            "TESSELLATED_SOLID",
            "TESSELLATED_SHELL",
            "TESSELLATED_GEOMETRIC_SET",
        ]) {
            let children = [
                "TESSELLATED_SOLID",
                "TESSELLATED_SHELL",
                "TESSELLATED_GEOMETRIC_SET",
            ]
            .into_iter()
            .find_map(|kind| record.partial(kind))
            .and_then(|partial| {
                let index = usize::from(record.partials.len() == 1);
                partial.parameters.get(index)
            })
            .and_then(ValueExt::list);
            for child in children.unwrap_or_default() {
                if let Some(child) = child.reference() {
                    of.entry(child).or_default().push(id);
                }
            }
        }
        for (id, record) in exchange.entities("TESSELLATED_ANNOTATION_OCCURRENCE") {
            if let Some(item) = super::pmi::occurrence_item(record) {
                of.entry(item).or_default().push(id);
            }
        }
        Self {
            exchange,
            placements,
            of,
            found: BTreeMap::new(),
        }
    }

    fn placements(
        &mut self,
        id: u64,
        ctx: &DecodeContext<'_>,
    ) -> Result<Vec<Option<Transform>>, CodecError> {
        if let Some(found) = self.found.get(&id) {
            return Ok(found.clone());
        }
        let _depth = ctx.enter_nested("step_tessellated_container_walk")?;
        let local = match self.exchange.records().get(id) {
            Some(record) if record.partial("REPOSITIONED_TESSELLATED_ITEM").is_some() => {
                tessellation_placement(record)
                    .and_then(|placement| self.placements.get(&placement))
                    .and_then(|placement| placement_transform(*placement))
            }
            _ => Some(Transform::identity()),
        };
        self.found.insert(id, Vec::new());
        let mut placements = Vec::new();
        for container in self.of.get(&id).cloned().unwrap_or_default() {
            for outer in self.placements(container, ctx)? {
                let placement = outer
                    .zip(local)
                    .and_then(|(outer, local)| outer.compose(local).ok());
                if placements.len() < MAX_REPOSITIONED_PLACEMENTS
                    && !placements.contains(&placement)
                {
                    placements.push(placement);
                }
            }
        }
        if placements.is_empty() {
            placements.push(local);
        }
        self.found.insert(id, placements.clone());
        Ok(placements)
    }
}

fn tessellation_placement(record: &RawRecord) -> Option<u64> {
    record
        .partial("REPOSITIONED_TESSELLATED_ITEM")?
        .parameters
        .last()?
        .reference()
}

fn tessellated_curve_parameter(record: &RawRecord, index: usize) -> Option<&Value> {
    let partial = record.partial("TESSELLATED_CURVE_SET")?;
    let offset = usize::from(record.partials.len() == 1);
    partial.parameters.get(index.checked_add(offset)?)
}

fn tessellated_line_strips(
    value: Option<&Value>,
    point_count: usize,
) -> Option<std::vec::Vec<std::vec::Vec<usize>>> {
    let strips = value.and_then(Value::list)?;
    if strips.is_empty() {
        return None;
    }
    let mut decoded = Vec::new();
    for strip in strips {
        let values = strip.list()?;
        if values.len() < 2 {
            return None;
        }
        let mut indices = Vec::new();
        for value in values {
            let index = value
                .integer()
                .and_then(|value| usize::try_from(value).ok())
                .and_then(|value| value.checked_sub(1))?;
            if index >= point_count {
                return None;
            }
            indices.push(index);
        }
        decoded.push(indices);
    }
    Some(decoded)
}

fn face_surface_reference(record: &RawRecord) -> Option<u64> {
    if record.partials.len() == 1
        && matches!(record.simple_name(), Some("ADVANCED_FACE" | "FACE_SURFACE"))
    {
        return record.parameter(2).and_then(Value::reference);
    }
    record
        .partials
        .iter()
        .filter(|partial| matches!(partial.name.as_str(), "ADVANCED_FACE" | "FACE_SURFACE"))
        .flat_map(|partial| partial.parameters.iter())
        .filter_map(Value::reference)
        .next_back()
}

pub(super) fn associate_free_geometric_set_members(
    exchange: &Exchange,
    ir: &mut CadIr,
    index: &CarrierIndex,
    owned: &OwnedCarriers,
    losses: &mut Vec<LossNote>,
) {
    for (_, set) in exchange.entities_any(&["GEOMETRIC_SET", "GEOMETRIC_CURVE_SET"]) {
        let Some(set_type) = entity_type(set, &["GEOMETRIC_SET", "GEOMETRIC_CURVE_SET"]) else {
            continue;
        };
        let Some(members) = named_parameter(set, set_type, 1).and_then(Value::list) else {
            continue;
        };
        for member in members.iter().filter_map(Value::reference) {
            let name = carrier_name(exchange, member, "geometric-set member name", losses);
            attach_unowned_carrier(ir, index, owned, (member, member), name.as_deref());
        }
    }
}

pub(super) fn associate_free_representation_members(
    exchange: &Exchange,
    ir: &mut CadIr,
    index: &CarrierIndex,
    owned: &OwnedCarriers,
    losses: &mut Vec<LossNote>,
) {
    for representation in exchange
        .matching_entity_ids(super::representation::is_representation_name)
        .filter_map(|id| exchange.records().get(id))
    {
        let Some(items) = super::representation::items(representation) else {
            continue;
        };
        for member in items {
            let name = carrier_name(exchange, member, "representation member name", losses);
            attach_unowned_carrier(ir, index, owned, (member, member), name.as_deref());
        }
    }
}

pub(super) fn associate_free_presentation_carriers(
    exchange: &Exchange,
    ir: &mut CadIr,
    index: &CarrierIndex,
    owned: &OwnedCarriers,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    for (style_id, target) in exchange.records().iter().filter_map(|(style_id, record)| {
        let target = super::presentation::styled_item_target(record)
            .or_else(|| super::pmi::drawn_item(record));
        target.map(|target| (*style_id, target))
    }) {
        associate_presentation_carrier(exchange, ir, index, owned, (target, style_id), losses);
    }
    for (plane_id, plane) in exchange.entities("ANNOTATION_PLANE") {
        for parameter in plane
            .partials
            .iter()
            .flat_map(|partial| partial.parameters.iter())
        {
            for target in super::reference::references(parameter, ctx) {
                let target = target?;
                if index.surfaces.contains_key(&target) {
                    associate_presentation_carrier(
                        exchange,
                        ir,
                        index,
                        owned,
                        (target, plane_id),
                        losses,
                    );
                }
            }
        }
    }
    Ok(())
}

fn associate_presentation_carrier(
    exchange: &Exchange,
    ir: &mut CadIr,
    index: &CarrierIndex,
    owned: &OwnedCarriers,
    (target, source_id): (u64, u64),
    losses: &mut Vec<LossNote>,
) {
    let name = carrier_name(exchange, target, "presentation carrier name", losses);
    attach_unowned_carrier(ir, index, owned, (target, source_id), name.as_deref());
}

fn carrier_name(
    exchange: &Exchange,
    target: u64,
    field: &str,
    losses: &mut Vec<LossNote>,
) -> Option<String> {
    let record = exchange.records().get(target)?;
    super::decode_metadata_name(exchange, record, target, &[], field, losses)
}

fn attach_unowned_carrier(
    ir: &mut CadIr,
    index: &CarrierIndex,
    owned: &OwnedCarriers,
    (target, source_id): (u64, u64),
    name: Option<&str>,
) {
    if let Some(index) = index.curves.get(&target) {
        if !owned.curves.contains(index) {
            attach_geometry_source(ir, FreeCarrier::Curve(index.0), source_id, name);
        }
    }
    if let Some(index) = index.points.get(&target).map(|point| &point.index) {
        if !owned.points.contains(index) {
            attach_geometry_source(ir, FreeCarrier::Point(index.0), source_id, name);
        }
    }
    if let Some(index) = index.surfaces.get(&target) {
        if !owned.surfaces.contains(index) {
            attach_geometry_source(ir, FreeCarrier::Surface(index.0), source_id, name);
        }
    }
}

fn entity_parameters<'a>(record: &'a RawRecord, name: &str) -> Option<&'a [Value]> {
    record
        .partial(name)
        .map(|partial| partial.parameters.as_slice())
}

fn transformation_parameter<'a>(
    record: &'a RawRecord,
    name: &str,
    index: usize,
) -> Option<&'a Value> {
    let parameters = &record.partial(name)?.parameters;
    let (attribute_count, offset): (usize, usize) = match (name, parameters.len()) {
        ("CARTESIAN_TRANSFORMATION_OPERATOR_3D", 6) => (5, 1),
        ("CARTESIAN_TRANSFORMATION_OPERATOR_3D", 8) => (5, 3),
        ("CARTESIAN_TRANSFORMATION_OPERATOR" | "CARTESIAN_TRANSFORMATION_OPERATOR_2D", 5) => (4, 1),
        ("CARTESIAN_TRANSFORMATION_OPERATOR" | "CARTESIAN_TRANSFORMATION_OPERATOR_2D", 7) => (4, 3),
        _ => return None,
    };
    if index < attribute_count {
        parameters.get(offset.checked_add(index)?)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LeafCurveEntity {
    Line,
    Circle,
    Ellipse,
    Parabola,
    Hyperbola,
    Polyline,
    BSplineWithKnots,
    UniformCurve,
    QuasiUniformCurve,
    BezierCurve,
}

impl LeafCurveEntity {
    const NAMES: &'static [&'static str] = &[
        "LINE",
        "CIRCLE",
        "ELLIPSE",
        "PARABOLA",
        "HYPERBOLA",
        "POLYLINE",
        "B_SPLINE_CURVE_WITH_KNOTS",
        "UNIFORM_CURVE",
        "QUASI_UNIFORM_CURVE",
        "BEZIER_CURVE",
    ];

    fn of(record: &RawRecord) -> Option<Self> {
        entity_type(record, Self::NAMES).and_then(|name| match name {
            "LINE" => Some(Self::Line),
            "CIRCLE" => Some(Self::Circle),
            "ELLIPSE" => Some(Self::Ellipse),
            "PARABOLA" => Some(Self::Parabola),
            "HYPERBOLA" => Some(Self::Hyperbola),
            "POLYLINE" => Some(Self::Polyline),
            "B_SPLINE_CURVE_WITH_KNOTS" => Some(Self::BSplineWithKnots),
            "UNIFORM_CURVE" => Some(Self::UniformCurve),
            "QUASI_UNIFORM_CURVE" => Some(Self::QuasiUniformCurve),
            "BEZIER_CURVE" => Some(Self::BezierCurve),
            _ => None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Line => "LINE",
            Self::Circle => "CIRCLE",
            Self::Ellipse => "ELLIPSE",
            Self::Parabola => "PARABOLA",
            Self::Hyperbola => "HYPERBOLA",
            Self::Polyline => "POLYLINE",
            Self::BSplineWithKnots => "B_SPLINE_CURVE_WITH_KNOTS",
            Self::UniformCurve => "UNIFORM_CURVE",
            Self::QuasiUniformCurve => "QUASI_UNIFORM_CURVE",
            Self::BezierCurve => "BEZIER_CURVE",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LeafSurfaceEntity {
    Plane,
    Cylindrical,
    Conical,
    Spherical,
    DegenerateToroidal,
    Toroidal,
    BSplineWithKnots,
    UniformSurface,
    QuasiUniformSurface,
    BezierSurface,
}

impl LeafSurfaceEntity {
    const NAMES: &'static [&'static str] = &[
        "PLANE",
        "CYLINDRICAL_SURFACE",
        "CONICAL_SURFACE",
        "SPHERICAL_SURFACE",
        "DEGENERATE_TOROIDAL_SURFACE",
        "TOROIDAL_SURFACE",
        "B_SPLINE_SURFACE_WITH_KNOTS",
        "UNIFORM_SURFACE",
        "QUASI_UNIFORM_SURFACE",
        "BEZIER_SURFACE",
    ];

    fn of(record: &RawRecord) -> Option<Self> {
        entity_type(record, Self::NAMES).and_then(|name| match name {
            "PLANE" => Some(Self::Plane),
            "CYLINDRICAL_SURFACE" => Some(Self::Cylindrical),
            "CONICAL_SURFACE" => Some(Self::Conical),
            "SPHERICAL_SURFACE" => Some(Self::Spherical),
            "DEGENERATE_TOROIDAL_SURFACE" => Some(Self::DegenerateToroidal),
            "TOROIDAL_SURFACE" => Some(Self::Toroidal),
            "B_SPLINE_SURFACE_WITH_KNOTS" => Some(Self::BSplineWithKnots),
            "UNIFORM_SURFACE" => Some(Self::UniformSurface),
            "QUASI_UNIFORM_SURFACE" => Some(Self::QuasiUniformSurface),
            "BEZIER_SURFACE" => Some(Self::BezierSurface),
            _ => None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Plane => "PLANE",
            Self::Cylindrical => "CYLINDRICAL_SURFACE",
            Self::Conical => "CONICAL_SURFACE",
            Self::Spherical => "SPHERICAL_SURFACE",
            Self::DegenerateToroidal => "DEGENERATE_TOROIDAL_SURFACE",
            Self::Toroidal => "TOROIDAL_SURFACE",
            Self::BSplineWithKnots => "B_SPLINE_SURFACE_WITH_KNOTS",
            Self::UniformSurface => "UNIFORM_SURFACE",
            Self::QuasiUniformSurface => "QUASI_UNIFORM_SURFACE",
            Self::BezierSurface => "BEZIER_SURFACE",
        }
    }
}

pub(super) fn non_point_geometry(record: &RawRecord) -> Option<&'static str> {
    entity_type(
        record,
        &[
            "DIRECTION",
            "VECTOR",
            "AXIS1_PLACEMENT",
            "AXIS2_PLACEMENT_2D",
            "AXIS2_PLACEMENT_3D",
        ],
    )
    .or_else(|| LeafCurveEntity::of(record).map(LeafCurveEntity::name))
    .or_else(|| LeafSurfaceEntity::of(record).map(LeafSurfaceEntity::name))
}

fn is_apll_leader_line(record: &RawRecord) -> bool {
    record.has_any_partial(&[
        "ANNOTATION_PLACEHOLDER_LEADER_LINE",
        "ANNOTATION_TO_ANNOTATION_LEADER_LINE",
        "ANNOTATION_TO_MODEL_LEADER_LINE",
        "AUXILIARY_LEADER_LINE",
    ])
}

fn first_named_list<'a>(
    record: &'a RawRecord,
    names: &[&str],
) -> Option<impl Iterator<Item = u64> + 'a> {
    let items = record
        .partials
        .iter()
        .find(|partial| names.iter().any(|name| partial.name == *name))
        .and_then(|partial| {
            partial
                .parameters
                .iter()
                .filter_map(Value::list)
                .find(|items| items.iter().all(|item| item.reference().is_some()))
        })?;
    Some(items.iter().filter_map(Value::reference))
}

fn vertex_point_reference(record: &RawRecord) -> Option<u64> {
    record
        .partial("VERTEX_POINT")
        .and_then(|partial| partial.parameters.iter().find_map(Value::reference))
}

fn edge_curve_geometry_reference(record: &RawRecord) -> Option<u64> {
    inherited_attribute(record, 3, &["EDGE_CURVE"], Value::reference)
}

#[derive(Clone, Copy)]
enum TrimMasterRepresentation {
    Parameter,
    Cartesian,
    Unspecified,
}

struct TrimParameterContext<'a> {
    points: &'a BTreeMap<u64, FinitePoint3>,
    geometry: Option<&'a SolvedCurveGeometry>,
    parameter_scale: f64,
    parameter_offset: f64,
    tolerance: f64,
    master_representation: TrimMasterRepresentation,
    record_id: u64,
    losses: &'a mut Vec<LossNote>,
    ctx: &'a DecodeContext<'a>,
}

/// The basis, the sense and the master representation, which is `None` where
/// the attribute holds no value of its type.
fn trimmed_curve_attributes(
    parameters: &[Value],
) -> Option<(u64, bool, Option<TrimMasterRepresentation>)> {
    let basis = parameters.get(1).and_then(Value::reference)?;
    let sense = parameters.get(4).and_then(Value::logical)?;
    let master_representation = match parameters.get(5).and_then(Value::enumeration) {
        Some("PARAMETER") => Some(TrimMasterRepresentation::Parameter),
        Some("CARTESIAN") => Some(TrimMasterRepresentation::Cartesian),
        Some("UNSPECIFIED") => Some(TrimMasterRepresentation::Unspecified),
        _ => None,
    };
    Some((basis, sense, master_representation))
}

fn surface_curve_basis(record: &RawRecord) -> Option<u64> {
    inherited_attribute(record, 1, &SURFACE_CURVE_NAMES, Value::reference)
}

pub(super) struct OwnedCarriers {
    curves: HashSet<CurveIndex>,
    surfaces: HashSet<SurfaceIndex>,
    points: HashSet<PointIndex>,
}

pub(super) fn topology_owned_carriers(ir: &CadIr, index: &CarrierIndex) -> OwnedCarriers {
    let mut curves = HashSet::new();
    for curve in ir
        .geometry
        .edges
        .iter()
        .filter_map(|edge| edge.curve())
        .chain(
            ir.geometry
                .coedges
                .iter()
                .filter_map(|coedge| coedge.use_curve.as_ref().map(|use_| &use_.curve)),
        )
        .filter_map(|curve| step_instance_id(curve.as_str()))
        .filter_map(|id| index.curves.get(&id).copied())
    {
        curves.insert(curve);
    }
    let mut surfaces = HashSet::new();
    for surface in ir
        .geometry
        .faces
        .iter()
        .filter_map(|face| step_instance_id(face.surface.as_str()))
        .filter_map(|id| index.surfaces.get(&id).copied())
    {
        surfaces.insert(surface);
    }
    let mut points = HashSet::new();
    for point in ir
        .geometry
        .vertices
        .iter()
        .filter_map(|vertex| step_instance_id(vertex.point.as_str()))
        .filter_map(|id| index.points.get(&id).map(|point| &point.index).copied())
    {
        points.insert(point);
    }
    OwnedCarriers {
        curves,
        surfaces,
        points,
    }
}

pub(super) fn associate_topology_carriers(
    exchange: &Exchange,
    ir: &mut CadIr,
    index: &CarrierIndex,
    owned: &OwnedCarriers,
) {
    for (edge_id, edge) in exchange.entities("EDGE_CURVE") {
        let Some(curve_step) = edge_curve_geometry_reference(edge)
            .and_then(|curve| curve_carrier_record(curve, exchange))
        else {
            continue;
        };
        if let Some(curve_index) = index.curves.get(&curve_step) {
            if !owned.curves.contains(curve_index) {
                attach_geometry_source(ir, FreeCarrier::Curve(curve_index.0), edge_id, None);
            }
        }
    }
    for (face_id, face) in exchange.entities_any(&["ADVANCED_FACE", "FACE_SURFACE"]) {
        let Some(surface_step) = face_surface_reference(face) else {
            continue;
        };
        if let Some(surface_index) = index.surfaces.get(&surface_step) {
            if !owned.surfaces.contains(surface_index) {
                attach_geometry_source(ir, FreeCarrier::Surface(surface_index.0), face_id, None);
            }
        }
    }
    for (vertex_id, vertex) in exchange.entities("VERTEX_POINT") {
        let Some(point_step) = vertex_point_reference(vertex) else {
            continue;
        };
        if let Some(point_index) = index.points.get(&point_step).map(|point| &point.index) {
            if !owned.points.contains(point_index) {
                attach_geometry_source(ir, FreeCarrier::Point(point_index.0), vertex_id, None);
            }
        }
    }
}

/// Associate the basis carrier owned by each valid replica with that replica.
///
/// A replica is the carrier used by topology, while its basis remains a
/// separate IR geometry entry because the transformed geometry stores the
/// basis inline. The basis is still a real STEP dependency and must not be
/// reported as an unowned carrier by generic IR validation.
pub(super) fn associate_replica_bases(exchange: &Exchange, ir: &mut CadIr, index: &CarrierIndex) {
    for (replica_id, record) in exchange.entities("CURVE_REPLICA") {
        let Some(parent_id) =
            named_parameter(record, "CURVE_REPLICA", 1).and_then(Value::reference)
        else {
            continue;
        };
        let Some(parent_index) = index.curves.get(&parent_id).copied() else {
            continue;
        };
        attach_geometry_source(ir, FreeCarrier::Curve(parent_index.0), replica_id, None);
    }
    for (replica_id, record) in exchange.entities("SURFACE_REPLICA") {
        let Some(parent_id) =
            named_parameter(record, "SURFACE_REPLICA", 1).and_then(Value::reference)
        else {
            continue;
        };
        let Some(parent_index) = index.surfaces.get(&parent_id).copied() else {
            continue;
        };
        attach_geometry_source(ir, FreeCarrier::Surface(parent_index.0), replica_id, None);
    }
}

pub(super) fn associate_pcurve_supports(exchange: &Exchange, ir: &mut CadIr, index: &CarrierIndex) {
    let mut owned_pcurves = BTreeSet::new();
    for pcurve in ir
        .geometry
        .coedges
        .iter()
        .flat_map(|coedge| coedge.pcurves.iter().map(|use_| use_.pcurve.as_str()))
        .chain(
            ir.geometry
                .loops
                .iter()
                .flat_map(|loop_| loop_.vertex_pcurves().map(|pcurve| pcurve.pcurve.as_str())),
        )
        .chain(
            ir.geometry
                .procedural_surfaces
                .iter()
                .filter_map(|surface| {
                    let ProceduralSurfaceDefinition::CurveBounded {
                        boundary_pcurves, ..
                    } = surface.definition()
                    else {
                        return None;
                    };
                    Some(boundary_pcurves)
                })
                .flatten()
                .map(cadmpeg_ir::ids::PcurveId::as_str),
        )
    {
        owned_pcurves.insert(pcurve);
    }

    for (pcurve_id, record) in exchange.entities("PCURVE") {
        let pcurve_identity = ids::data(kind!("pcurve"), pcurve_id);
        if !owned_pcurves.contains(pcurve_identity.as_str()) {
            continue;
        }
        let Some(surface_id) = named_parameter(record, "PCURVE", 1).and_then(Value::reference)
        else {
            continue;
        };
        let Some(surface_index) = index.surfaces.get(&surface_id).copied() else {
            continue;
        };
        if ir.geometry.surfaces[surface_index.0]
            .source_object
            .is_none()
        {
            ir.geometry.surfaces[surface_index.0].source_object =
                Some(super::step_source_association(pcurve_id));
        }
    }
}

pub(super) fn associate_surface_curve_supports(
    exchange: &Exchange,
    ir: &mut CadIr,
    index: &CarrierIndex,
    owned: &OwnedCarriers,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let retained = retained_surface_curve_ids(exchange, index, owned, ctx)?;
    for (surface_curve_id, record) in exchange.entities_any(&SURFACE_CURVE_NAMES) {
        if !retained.contains(&surface_curve_id) {
            continue;
        }
        if let Some(curve_index) = surface_curve_basis(record)
            .and_then(|basis| index.curves.get(&basis))
            .copied()
        {
            attach_geometry_source(
                ir,
                FreeCarrier::Curve(curve_index.0),
                surface_curve_id,
                None,
            );
        }
        for surface_id in surface_curve_supports(record, exchange, index) {
            let Some(surface_index) = index.surfaces.get(&surface_id).copied() else {
                continue;
            };
            attach_geometry_source(
                ir,
                FreeCarrier::Surface(surface_index.0),
                surface_curve_id,
                None,
            );
        }
    }
    Ok(())
}

fn retained_surface_curve_ids(
    exchange: &Exchange,
    index: &CarrierIndex,
    owned: &OwnedCarriers,
    ctx: &DecodeContext<'_>,
) -> Result<BTreeSet<u64>, CodecError> {
    let mut retained = BTreeSet::new();

    for (_, edge) in exchange.entities("EDGE_CURVE") {
        let Some(surface_curve) = edge_curve_geometry_reference(edge) else {
            continue;
        };
        let Some(record) = exchange.records().get(surface_curve) else {
            continue;
        };
        if !is_surface_curve_record(record) {
            continue;
        }
        let Some(basis) = surface_curve_basis(record) else {
            continue;
        };
        if index
            .curves
            .get(&basis)
            .is_some_and(|curve| owned.curves.contains(curve))
        {
            retained.insert(surface_curve);
        }
    }

    for (_, set) in exchange.entities_any(&["GEOMETRIC_SET", "GEOMETRIC_CURVE_SET"]) {
        let Some(set_type) = entity_type(set, &["GEOMETRIC_SET", "GEOMETRIC_CURVE_SET"]) else {
            continue;
        };
        let Some(members) = named_parameter(set, set_type, 1).and_then(Value::list) else {
            continue;
        };
        for member in members.iter().filter_map(Value::reference) {
            if decoded_surface_curve(member, exchange, index) {
                retained.insert(member);
            }
        }
    }

    for representation in exchange
        .matching_entity_ids(super::representation::is_representation_name)
        .filter_map(|id| exchange.records().get(id))
    {
        let Some(items) = super::representation::items(representation) else {
            continue;
        };
        for item in items {
            if decoded_surface_curve(item, exchange, index) {
                retained.insert(item);
            }
        }
    }

    for record in exchange.records().values() {
        if let Some(target) = super::presentation::styled_item_target(record) {
            if decoded_surface_curve(target, exchange, index) {
                retained.insert(target);
            }
        }
    }
    for (_, plane) in exchange.entities("ANNOTATION_PLANE") {
        for parameter in plane
            .partials
            .iter()
            .flat_map(|partial| partial.parameters.iter())
        {
            for target in super::reference::references(parameter, ctx) {
                let target = target?;
                if decoded_surface_curve(target, exchange, index) {
                    retained.insert(target);
                }
            }
        }
    }

    Ok(retained)
}

fn decoded_surface_curve(id: u64, exchange: &Exchange, index: &CarrierIndex) -> bool {
    let Some(record) = exchange.records().get(id) else {
        return false;
    };
    is_surface_curve_record(record)
        && surface_curve_basis(record).is_some_and(|basis| index.curves.contains_key(&basis))
}

fn is_surface_curve_record(record: &RawRecord) -> bool {
    record.has_any_partial(&SURFACE_CURVE_NAMES)
}

fn surface_curve_supports<'a>(
    record: &'a RawRecord,
    exchange: &'a Exchange,
    index: &'a CarrierIndex,
) -> impl Iterator<Item = u64> + 'a {
    listed_pcurves(record).filter_map(move |associated| {
        let surface = exchange
            .records()
            .get(associated)
            .and_then(|record| named_parameter(record, "PCURVE", 1))
            .and_then(Value::reference)
            .or_else(|| {
                index
                    .surfaces
                    .contains_key(&associated)
                    .then_some(associated)
            });
        surface.filter(|surface| index.surfaces.contains_key(surface))
    })
}

fn resolve_unit_scales(
    exchange: &Exchange,
    default_length: PositiveReal,
    default_angle: PositiveReal,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<UnitScales, CodecError> {
    let mut contexts = BTreeMap::new();
    let mut needs_length_scope = false;
    let mut needs_angle_scope = false;
    for representation in exchange
        .records()
        .values()
        .filter(|record| is_unit_owning_representation(record))
    {
        let Some(context_id) = representation_context(representation) else {
            continue;
        };
        if contexts.contains_key(&context_id) {
            continue;
        }
        let scales = context_unit_scales(context_id, exchange, ctx)?;
        needs_length_scope |= scales.0.is_some_and(|scale| scale != default_length);
        needs_angle_scope |= scales.1.is_some_and(|scale| scale != default_angle);
        contexts.insert(context_id, scales);
    }
    if !needs_length_scope && !needs_angle_scope {
        return Ok(UnitScales {
            default_length,
            default_angle,
            length: BTreeMap::new(),
            angle: BTreeMap::new(),
        });
    }
    let mut length_candidates = BTreeMap::<u64, Option<PositiveReal>>::new();
    let mut angle_candidates = BTreeMap::<u64, Option<PositiveReal>>::new();
    for (&representation_id, representation) in exchange.records() {
        if !is_unit_owning_representation(representation) {
            continue;
        }
        let Some(context_id) = representation_context(representation) else {
            continue;
        };
        let Some(&(length, angle)) = contexts.get(&context_id) else {
            continue;
        };
        let length = length.filter(|_| needs_length_scope);
        let angle = angle.filter(|_| needs_angle_scope);
        if length.is_none() && angle.is_none() {
            continue;
        }
        if let Some(length) = length {
            add_unit_candidate(&mut length_candidates, representation_id, length);
        }
        if let Some(angle) = angle {
            add_unit_candidate(&mut angle_candidates, representation_id, angle);
        }
        let Some(items) = super::representation::items(representation) else {
            continue;
        };
        let mut members = BTreeSet::new();
        for item in items {
            collect_unit_scope_members(item, exchange, &mut members, ctx)?;
        }
        for member in members {
            if let Some(length) = length {
                add_unit_candidate(&mut length_candidates, member, length);
            }
            if let Some(angle) = angle {
                add_unit_candidate(&mut angle_candidates, member, angle);
            }
        }
    }
    let length = finalize_unit_candidates(length_candidates, default_length, "length", losses);
    let angle = finalize_unit_candidates(angle_candidates, default_angle, "plane-angle", losses);
    Ok(UnitScales {
        default_length,
        default_angle,
        length,
        angle,
    })
}

fn add_unit_candidate(
    candidates: &mut BTreeMap<u64, Option<PositiveReal>>,
    id: u64,
    scale: PositiveReal,
) {
    if let Some(candidate) = candidates.get_mut(&id) {
        if candidate.is_some_and(|first| !same_scale(first, scale)) {
            *candidate = None;
        }
    } else {
        candidates.insert(id, Some(scale));
    }
}

fn finalize_unit_candidates(
    candidates: BTreeMap<u64, Option<PositiveReal>>,
    default: PositiveReal,
    dimension: &str,
    losses: &mut Vec<LossNote>,
) -> std::collections::BTreeMap<u64, cadmpeg_ir::scalar::PositiveReal> {
    let mut selected = BTreeMap::new();
    let mut ambiguous: usize = 0;
    for (id, candidate) in candidates {
        match candidate {
            Some(scale) if scale != default => {
                selected.insert(id, scale);
            }
            Some(_) => {}
            None => {
                if let Some(next) = ambiguous.checked_add(1) {
                    ambiguous = next;
                }
            }
        }
    }
    if ambiguous > 0 {
        losses.push(StepLossCode::ConflictingRepresentationUnits.note(format!(
                "{ambiguous} geometry record(s) belong to representations with conflicting {dimension} units; source-order unit selection was not applied"
            )));
    }
    selected
}

fn unique_scale(values: &[PositiveReal]) -> Option<PositiveReal> {
    let first = *values.first()?;
    values
        .iter()
        .all(|value| same_scale(*value, first))
        .then_some(first)
}

fn same_scale(left: PositiveReal, right: PositiveReal) -> bool {
    let left = left.get();
    let right = right.get();
    let tolerance = EPS_GEOMETRY_READ_EXACT_GEOMETRY * left.abs().max(right.abs()).max(1.0);
    (left - right).abs() <= tolerance
}

pub(super) fn is_representation_record(record: &RawRecord) -> bool {
    record.any_partial(super::representation::is_representation_name)
}

fn is_presentation_or_style_record(record: &RawRecord) -> bool {
    record.has_any_partial(&[
        "PRESENTATION_REPRESENTATION",
        "GEOMETRIC_PRESENTATION_REPRESENTATION",
        "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION",
        "PRESENTATION_AREA",
        "PRESENTATION_VIEW",
        "DRAWING_SHEET_REVISION",
        "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_AREA",
        "MECHANICAL_DESIGN_SHADED_PRESENTATION_AREA",
        "PRESENTATION_STYLE_ASSIGNMENT",
        "PRESENTATION_STYLE_BY_CONTEXT",
    ])
}

fn is_unit_owning_representation(record: &RawRecord) -> bool {
    is_representation_record(record) && !is_presentation_or_style_record(record)
}

pub(super) fn presentation_only_contexts(exchange: &Exchange) -> BTreeSet<u64> {
    let mut unit_owning = BTreeSet::new();
    let mut presentation = BTreeSet::new();
    for record in exchange.records().values() {
        let Some(context_id) = representation_context(record) else {
            continue;
        };
        if is_unit_owning_representation(record) {
            unit_owning.insert(context_id);
        } else if is_presentation_or_style_record(record) {
            presentation.insert(context_id);
        }
    }
    if unit_owning.is_empty() {
        return BTreeSet::new();
    }
    presentation.difference(&unit_owning).copied().collect()
}

pub(super) fn representation_context(record: &RawRecord) -> Option<u64> {
    record
        .partials
        .iter()
        .filter(|partial| super::representation::is_representation_name(&partial.name))
        .flat_map(|partial| partial.parameters.iter().rev())
        .find_map(Value::reference)
}

pub(super) fn context_unit_scales(
    id: u64,
    exchange: &Exchange,
    ctx: &DecodeContext<'_>,
) -> Result<(Option<PositiveReal>, Option<PositiveReal>), CodecError> {
    let Some(context) = exchange.records().get(id) else {
        return Ok((None, None));
    };
    let mut length_values = Vec::new();
    let mut angle_values = Vec::new();
    for unit in assigned_units(context) {
        if let Some(scale) = unit_scale_mm(unit, exchange, &mut BTreeSet::new(), ctx)? {
            length_values.push(scale);
        }
        if let Some(scale) = unit_scale_radians(unit, exchange, &mut BTreeSet::new(), ctx)? {
            angle_values.push(scale);
        }
    }
    let length = unique_scale(&length_values);
    let angle = unique_scale(&angle_values);
    Ok((length, angle))
}

fn collect_unit_scope_members(
    id: u64,
    exchange: &Exchange,
    members: &mut BTreeSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let _root_depth = ctx.enter_nested("step_unit_scope_walk")?;
    let mut pending = Vec::new();
    let mut next = Some(id);
    while let Some(current) = next.take().or_else(|| pending.pop()) {
        let _nested = (current != id)
            .then(|| ctx.enter_nested("step_unit_scope_walk"))
            .transpose()?;
        let Some(record) = exchange.records().get(current) else {
            continue;
        };
        if is_unit_record(record)
            || is_representation_context_record(record)
            || is_presentation_or_style_record(record)
        {
            continue;
        }
        if !members.insert(current) || record.partial("PCURVE").is_some() {
            continue;
        }
        if let Some(target) = super::presentation::styled_item_target(record).or_else(|| {
            let parameters = &record
                .partial("CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM")?
                .parameters;
            parameters
                .get(parameters.len().checked_sub(3)?)
                .and_then(Value::reference)
        }) {
            pending.push(target);
            continue;
        }
        if let Some(mapped) = record.partial("MAPPED_ITEM") {
            if let Some(target) = mapped.parameters.last().and_then(Value::reference) {
                pending.push(target);
            }
            continue;
        }
        for parameter in record
            .partials
            .iter()
            .flat_map(|partial| &partial.parameters)
        {
            for reference in super::reference::references(parameter, ctx) {
                let reference = reference?;
                let Some(referenced) = exchange.records().get(reference) else {
                    continue;
                };
                if is_representation_record(referenced)
                    || is_unit_record(referenced)
                    || is_representation_context_record(referenced)
                {
                    continue;
                }
                pending.push(reference);
            }
        }
    }
    Ok(())
}

fn is_unit_record(record: &RawRecord) -> bool {
    record.has_any_partial(&[
        "LENGTH_UNIT",
        "PLANE_ANGLE_UNIT",
        "SOLID_ANGLE_UNIT",
        "NAMED_UNIT",
        "SI_UNIT",
        "CONVERSION_BASED_UNIT",
    ])
}

fn is_representation_context_record(record: &RawRecord) -> bool {
    record.has_any_partial(&[
        "REPRESENTATION_CONTEXT",
        "GEOMETRIC_REPRESENTATION_CONTEXT",
        "GLOBAL_UNIT_ASSIGNED_CONTEXT",
        "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT",
    ])
}

enum AngleUnitScale {
    Resolved(PositiveReal),
    Absent,
    Unresolved,
}

fn plane_angle_scale(
    exchange: &Exchange,
    ctx: &DecodeContext<'_>,
) -> Result<AngleUnitScale, CodecError> {
    let presentation_only = presentation_only_contexts(exchange);
    let mut context_scales = Vec::new();
    let mut has_context_unit = false;

    for (&context_id, record) in exchange.records() {
        if presentation_only.contains(&context_id) {
            continue;
        }
        let unit_ids = assigned_units_of(record, "PLANE_ANGLE_UNIT", exchange).collect::<Vec<_>>();
        if unit_ids.is_empty() {
            continue;
        }
        has_context_unit = true;
        let mut scales = Vec::new();
        for id in unit_ids {
            let Some(scale) = unit_scale_radians(id, exchange, &mut BTreeSet::new(), ctx)? else {
                return Ok(AngleUnitScale::Unresolved);
            };
            scales.push(scale);
        }
        let Some(scale) = unique_scale(&scales) else {
            return Ok(AngleUnitScale::Unresolved);
        };
        context_scales.push(scale);
    }

    if has_context_unit {
        return Ok(unique_scale(&context_scales)
            .map_or(AngleUnitScale::Unresolved, AngleUnitScale::Resolved));
    }

    let mut scales = Vec::new();
    for (&id, _) in exchange
        .records()
        .iter()
        .filter(|(_, record)| record.partial("PLANE_ANGLE_UNIT").is_some())
    {
        let Some(scale) = unit_scale_radians(id, exchange, &mut BTreeSet::new(), ctx)? else {
            return Ok(AngleUnitScale::Unresolved);
        };
        scales.push(scale);
    }
    if scales.is_empty() {
        return Ok(AngleUnitScale::Absent);
    }
    Ok(unique_scale(&scales).map_or(AngleUnitScale::Unresolved, AngleUnitScale::Resolved))
}

const DEGREE_RADIANS: f64 = std::f64::consts::PI / 180.0;

/// A stated degree factor within this fraction of `π/180` agrees with it.
/// The bound is half a unit in the ninth significant digit of `π/180`,
/// relative to it, so it holds each rounding of `π/180` to nine or more
/// digits, such as `0.0174532925`. It lies far below the `1/57.3`
/// approximation (about 7.4e-5).
const DEGREE_FACTOR_RELATIVE_TOLERANCE: f64 = 0.5e-10 / DEGREE_RADIANS;

fn is_degree_unit(record: &RawRecord, exchange: &Exchange) -> bool {
    if record.partial("PLANE_ANGLE_UNIT").is_none() {
        return false;
    }
    let Some(Value::String(bytes)) = record
        .partial("CONVERSION_BASED_UNIT")
        .and_then(|unit| unit.parameters.first())
    else {
        return false;
    };
    exchange
        .decode_string(bytes)
        .is_ok_and(|name| name.trim().eq_ignore_ascii_case("degree"))
}

fn stated_conversion_radians(
    record: &RawRecord,
    exchange: &Exchange,
    active: &mut BTreeSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<f64>, CodecError> {
    let Some((value, base_id)) = super::measures::conversion_factor(exchange, record) else {
        return Ok(None);
    };
    Ok(unit_scale_radians(base_id, exchange, active, ctx)?.map(|base| value * base.get()))
}

fn degree_factor_corrections(
    exchange: &Exchange,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    for (id, record) in exchange.entities_any(&["CONVERSION_BASED_UNIT"]) {
        if !is_degree_unit(record, exchange) {
            continue;
        }
        let Some(stated) = stated_conversion_radians(record, exchange, &mut BTreeSet::new(), ctx)?
        else {
            continue;
        };
        if (stated / DEGREE_RADIANS - 1.0).abs() > DEGREE_FACTOR_RELATIVE_TOLERANCE {
            losses.push(StepLossCode::AngleUnitFactorCorrected.note(format!(
                "plane-angle unit #{id} named degree states {stated:e} rad; the reader reads \
                 it as π/180 = {DEGREE_RADIANS:e} rad"
            )));
        }
    }
    Ok(())
}

pub(super) fn unit_scale_radians(
    id: u64,
    exchange: &Exchange,
    active: &mut BTreeSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<PositiveReal>, CodecError> {
    let _depth = ctx.enter_nested("step_angle_unit_scale_walk")?;
    if active.contains(&id) {
        return Ok(None);
    }
    active.insert(id);
    let result = (|| -> Result<Option<f64>, CodecError> {
        let Some(record) = exchange.records().get(id) else {
            return Ok(None);
        };
        if let Some(unit) = record.partial("SI_UNIT") {
            if unit.parameters.get(1).and_then(Value::enumeration) == Some("RADIAN") {
                let prefix = match unit.parameters.first() {
                    Some(Value::Omitted) => Some(1.0),
                    Some(Value::Enumeration(prefix)) => si_prefix(prefix),
                    _ => None,
                };
                Ok(prefix)
            } else {
                Ok(None)
            }
        } else if record.partial("CONVERSION_BASED_UNIT").is_some() {
            let stated = stated_conversion_radians(record, exchange, active, ctx)?;
            if is_degree_unit(record, exchange) {
                Ok(stated.map(|_| DEGREE_RADIANS))
            } else {
                Ok(stated)
            }
        } else {
            Ok(None)
        }
    })();
    active.remove(&id);
    Ok(result?.and_then(PositiveReal::new))
}

pub(super) fn unit_scale_mm(
    id: u64,
    exchange: &Exchange,
    active: &mut BTreeSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<PositiveReal>, CodecError> {
    let (_, scale) = units::describe_length_unit(id, exchange, active, ctx)?;
    Ok(scale)
}

const SI_MICRO: f64 = EPS_GEOMETRY_READ_COARSE_GEOMETRY;
const SI_NANO: f64 = EPS_GEOMETRY_READ_GEOMETRY;
const SI_PICO: f64 = EPS_GEOMETRY_READ_EXACT_GEOMETRY;

pub(super) fn si_prefix(prefix: &str) -> Option<f64> {
    Some(match prefix {
        "EXA" => 1e18,
        "PETA" => 1e15,
        "TERA" => 1e12,
        "GIGA" => 1e9,
        "MEGA" => 1e6,
        "KILO" => 1e3,
        "HECTO" => 1e2,
        "DECA" => 1e1,
        "DECI" => 1e-1,
        "CENTI" => 1e-2,
        "MILLI" => 1e-3,
        "MICRO" => SI_MICRO,
        "NANO" => SI_NANO,
        "PICO" => SI_PICO,
        "FEMTO" => 1e-15,
        "ATTO" => 1e-18,
        _ => return None,
    })
}

fn context_length_uncertainties(
    context: &RawRecord,
    exchange: &Exchange,
    ctx: &DecodeContext<'_>,
) -> Result<(Vec<PositiveLength>, usize), CodecError> {
    let Some(references) = context
        .partial("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT")
        .and_then(|partial| partial.parameters.first())
        .and_then(Value::list)
    else {
        return Ok((Vec::new(), 0));
    };
    let mut measures = Vec::new();
    let mut named_count: usize = 0;
    let mut named_value = None;
    let mut unresolved: usize = 0;
    for uncertainty_id in references.iter().filter_map(Value::reference) {
        let Some(measure) = exchange.records().get(uncertainty_id) else {
            unresolved = unresolved.checked_add(1).ok_or_else(|| {
                CodecError::malformed("unresolved uncertainty count overflows usize")
            })?;
            continue;
        };
        let Some(value) = record_values(measure).find_map(ValueExt::typed_number) else {
            unresolved = unresolved.checked_add(1).ok_or_else(|| {
                CodecError::malformed("unresolved uncertainty count overflows usize")
            })?;
            continue;
        };
        let Some(unit) = record_values(measure).find_map(Value::reference) else {
            unresolved = unresolved.checked_add(1).ok_or_else(|| {
                CodecError::malformed("unresolved uncertainty count overflows usize")
            })?;
            continue;
        };
        if let Some(scale) = unit_scale_mm(unit, exchange, &mut BTreeSet::new(), ctx)? {
            let Some(result) = PositiveLength::new(value * scale.get()) else {
                unresolved = unresolved.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("unresolved uncertainty count overflows usize")
                })?;
                continue;
            };
            let named_distance_accuracy = measure
                .partial("UNCERTAINTY_MEASURE_WITH_UNIT")
                .and_then(|partial| partial.parameters.get(2))
                .and_then(|value| string_value(value, exchange))
                .is_some_and(|name| name.eq_ignore_ascii_case("distance_accuracy_value"));
            if named_distance_accuracy {
                named_count = named_count.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("named uncertainty count overflows usize")
                })?;
                named_value = Some(result);
            }
            measures.push(result);
        } else if unit_scale_radians(unit, exchange, &mut BTreeSet::new(), ctx)?.is_none() {
            unresolved = unresolved.checked_add(1).ok_or_else(|| {
                CodecError::malformed("unresolved uncertainty count overflows usize")
            })?;
        }
    }

    if named_count == 1 {
        measures.clear();
        if let Some(value) = named_value {
            measures.push(value);
        }
    }
    Ok((measures, unresolved))
}

enum LinearUncertainty {
    Value(PositiveLength),
    Empty {
        unresolved: usize,
    },
    Ambiguous {
        first: PositiveLength,
        second: PositiveLength,
        rest: Vec<PositiveLength>,
        unresolved: usize,
    },
}

fn linear_uncertainty(
    exchange: &Exchange,
    ctx: &DecodeContext<'_>,
) -> Result<(LinearUncertainty, BTreeMap<u64, Vec<PositiveLength>>), CodecError> {
    let presentation_only = presentation_only_contexts(exchange);
    let mut candidates: Vec<PositiveLength> = Vec::new();
    let mut by_context = BTreeMap::new();
    let mut unresolved: usize = 0;
    for (id, context) in exchange.entities("GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT") {
        if presentation_only.contains(&id) {
            continue;
        }
        let (mut context_candidates, context_unresolved) =
            context_length_uncertainties(context, exchange, ctx)?;
        unresolved = unresolved.checked_add(context_unresolved).ok_or_else(|| {
            CodecError::malformed("unresolved linear uncertainty count overflows usize")
        })?;
        for &candidate in &context_candidates {
            if !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
        if !context_candidates.is_empty() {
            context_candidates.sort_by(|left, right| left.get().total_cmp(&right.get()));
            by_context.insert(id, context_candidates);
        }
    }
    candidates.sort_by(|left, right| left.get().total_cmp(&right.get()));

    let projection = match candidates.len() {
        0 => LinearUncertainty::Empty { unresolved },
        1 => LinearUncertainty::Value(candidates[0]),
        _ => {
            let first = candidates.remove(0);

            let second = candidates.remove(0);
            LinearUncertainty::Ambiguous {
                first,
                second,
                rest: candidates,
                unresolved,
            }
        }
    };
    Ok((projection, by_context))
}

fn string_value(value: &Value, exchange: &Exchange) -> Option<String> {
    let Value::String(bytes) = value else {
        return None;
    };
    exchange.decode_string(bytes).ok()
}

fn trim_parameter(
    value: &Value,
    context: &mut TrimParameterContext<'_>,
) -> Result<Option<f64>, CodecError> {
    let (parameter, cartesian) = trim_selectors(value);
    let cartesian = cartesian.filter(|_| context.geometry.is_some());
    select_trim_parameter(parameter, cartesian, context)
}

/// Whether `master_representation` prefers a Cartesian point select over a
/// parameter value. Only `.CARTESIAN.` does; `.PARAMETER.`, `.UNSPECIFIED.`,
/// and an absent value prefer a parameter select.
pub(super) fn prefers_cartesian_trim(master: Option<&str>) -> bool {
    master == Some("CARTESIAN")
}

pub(super) fn trim_selectors(value: &Value) -> (Option<&Value>, Option<&Value>) {
    match value {
        Value::List(values) => (
            values
                .iter()
                .find(|value| matches!(value, Value::Typed(name, _) if name == "PARAMETER_VALUE"))
                .or_else(|| values.iter().find(|value| is_parameter_trim_value(value))),
            values
                .iter()
                .find(|value| matches!(value, Value::Reference(_))),
        ),
        value if is_parameter_trim_value(value) => (Some(value), None),
        Value::Reference(_) => (None, Some(value)),
        _ => (None, None),
    }
}

fn trimmed_curve_parameter_range(
    geometry: &SolvedCurveGeometry,
    start: f64,
    end: f64,
    sense: bool,
) -> [f64; 2] {
    let period = geometry
        .period()
        .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints);
    directed_parameter_range(period, start, end, sense).0
}

fn directed_parameter_range(
    domain: Option<[f64; 2]>,
    mut start: f64,
    mut end: f64,
    sense: bool,
) -> ([f64; 2], bool) {
    if let Some(domain) = domain {
        if sense && end < start {
            end = shift_periodic_parameter(end, domain);
        } else if !sense && start < end {
            start = shift_periodic_parameter(start, domain);
        }
    }
    if start <= end {
        ([start, end], sense)
    } else {
        ([end, start], false)
    }
}

fn is_parameter_trim_value(value: &Value) -> bool {
    match value {
        Value::Integer(_) | Value::Real(_) => true,
        Value::Typed(name, _) => name == "PARAMETER_VALUE",
        _ => false,
    }
}

fn trim_parameter_value(
    value: &Value,
    context: &TrimParameterContext<'_>,
) -> Result<Option<f64>, CodecError> {
    let _depth = context.ctx.enter_nested("step_trim_parameter_value_walk")?;
    let scale = context.parameter_scale;
    match value {
        Value::Integer(value) => Ok(cadmpeg_core::convert::f64_from_i64(*value)
            .map(|value| scale * value + context.parameter_offset)),
        Value::Real(value) => Ok(Some(scale * value.get() + context.parameter_offset)),
        Value::Typed(name, value) if name == "PARAMETER_VALUE" => {
            trim_parameter_value(value, context)
        }
        _ => Ok(None),
    }
}

fn trim_cartesian_parameter(
    value: &Value,
    context: &TrimParameterContext<'_>,
) -> Result<Option<f64>, CodecError> {
    let Value::Reference(id) = value else {
        return Ok(None);
    };
    let Some(point) = context.points.get(id) else {
        return Ok(None);
    };
    let Some(geometry) = context.geometry else {
        return Ok(None);
    };
    curve_parameter_at_point(context.ctx, geometry, point.get(), context.tolerance)
}

/// The parameter of a trim select. `master_representation` chooses only
/// between two forms that are both stated, and a preferred form that gives no
/// parameter leaves the choice to the other.
fn select_trim_parameter(
    parameter: Option<&Value>,
    cartesian: Option<&Value>,
    context: &mut TrimParameterContext<'_>,
) -> Result<Option<f64>, CodecError> {
    let master = context.master_representation;
    let point_first = matches!(master, TrimMasterRepresentation::Cartesian);
    let read = |point: bool, context: &TrimParameterContext<'_>| match (point, parameter, cartesian)
    {
        (true, _, Some(value)) => trim_cartesian_parameter(value, context),
        (false, Some(value), _) => trim_parameter_value(value, context),
        _ => Ok(None),
    };
    if let Some(preferred) = read(point_first, context)? {
        return Ok(Some(preferred));
    }
    let other = read(!point_first, context)?;
    let id = context.record_id;
    let (preferred, preference, used) = if point_first {
        (cartesian, "CARTESIAN", "parameter")
    } else {
        (parameter, "PARAMETER", "Cartesian")
    };
    if preferred.is_some() {
        if other.is_some() {
            context
                .losses
                .push(StepLossCode::TrimSelectorAssumed.note(format!(
                    "TRIMMED_CURVE #{id} has a {preference} trim selector that gives no parameter of its basis curve; the {used} trim selector is used"
                )));
        }
    } else if !matches!(master, TrimMasterRepresentation::Unspecified)
        && parameter.or(cartesian).is_some()
    {
        context.losses.push(StepLossCode::DecodeWarning.note(format!(
            "TRIMMED_CURVE #{id} fell back to a {used} trim selector because master_representation is .{preference}."
        )));
    }
    Ok(other)
}

fn first_projected_axis(axis: UnitVector3) -> Option<UnitVector3> {
    axis.perpendicular_direction(*default_reference_axis(axis).as_raw())
}

fn curve_parameter_at_point(
    ctx: &DecodeContext<'_>,
    geometry: &SolvedCurveGeometry,
    point: Point3,
    tolerance: f64,
) -> Result<Option<f64>, CodecError> {
    let offset =
        |origin: Point3| Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
    let parameter = match geometry {
        SolvedCurveGeometry::Line(line_curve) => {
            let origin = line_curve.origin().get();
            let direction = *line_curve.direction().as_raw();
            offset(origin).dot(direction)
        }
        SolvedCurveGeometry::Circle(circle_curve) => {
            let center = circle_curve.center().get();
            let axis = circle_curve.frame().axis().as_raw();
            let ref_direction = circle_curve.frame().reference().as_raw();
            let radial = offset(center);
            let y_axis = axis.cross(*ref_direction);
            radial.dot(y_axis).atan2(radial.dot(*ref_direction))
        }
        SolvedCurveGeometry::Ellipse(ellipse_curve) => {
            let center = ellipse_curve.center().get();
            let axis = ellipse_curve.frame().axis().as_raw();
            let major_direction = ellipse_curve.frame().reference().as_raw();
            let major_radius = ellipse_curve.major_radius().get();
            let minor_radius = ellipse_curve.minor_radius().get();
            let radial = offset(center);
            let minor_direction = axis.cross(*major_direction);
            (radial.dot(minor_direction) / minor_radius)
                .atan2(radial.dot(*major_direction) / major_radius)
        }
        SolvedCurveGeometry::Nurbs(curve) => {
            let Some(domain) = nurbs_curve_parameter_domain(curve)
                .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
            else {
                return Ok(None);
            };
            return nurbs_curve_parameter_near_point(
                ctx,
                curve,
                point,
                tolerance,
                (domain[0] + domain[1]) * 0.5,
            )
            .map(|parameter| parameter.map(FiniteReal::get));
        }
        SolvedCurveGeometry::Transformed(placed) => {
            let Some(inverse) = placed.transform().try_inverse_affine().ok() else {
                return Ok(None);
            };
            let Some(mapped) = inverse.apply_point(point) else {
                return Ok(None);
            };
            return curve_parameter_at_point(ctx, placed.basis(), mapped.get(), tolerance);
        }
        _ => return Ok(None),
    };
    if !parameter.is_finite() {
        return Ok(None);
    }
    let evaluated = match cadmpeg_ir::eval::decode::curve_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
        geometry,
        parameter,
    ) {
        Ok(point) => point.get(),
        Err(cadmpeg_ir::eval::EvaluationFailure::ResourceLimit(limit)) => {
            return Err(CodecError::ResourceLimit(limit));
        }
        Err(_) => return Ok(None),
    };
    let dx = evaluated.x - point.x;
    let dy = evaluated.y - point.y;
    let dz = evaluated.z - point.z;
    let distance = (dx * dx + dy * dy + dz * dz).sqrt();
    Ok((distance.is_finite() && distance <= tolerance).then_some(parameter))
}

struct DeferredQueue {
    queue: VecDeque<u64>,
    waiting_on: HashMap<u64, Vec<u64>>,
}

impl DeferredQueue {
    fn new(ids: impl IntoIterator<Item = u64>) -> Self {
        Self {
            queue: ids.into_iter().collect(),
            waiting_on: HashMap::new(),
        }
    }

    fn pop(&mut self) -> Option<u64> {
        self.queue.pop_front()
    }

    fn defer(&mut self, dependency: u64, id: u64) {
        self.waiting_on.entry(dependency).or_default().push(id);
    }

    fn wake(&mut self, id: u64) {
        if let Some(dependents) = self.waiting_on.remove(&id) {
            self.queue.extend(dependents);
        }
    }
}

fn composite_curve_dependencies<'a>(
    record: &'a RawRecord,
    exchange: &'a Exchange,
) -> impl Iterator<Item = u64> + 'a {
    composite_curve_parameters(record)
        .and_then(|(parameters, offset)| parameters.get(offset))
        .and_then(Value::list)
        .into_iter()
        .flatten()
        .filter_map(Value::reference)
        .filter_map(|segment| exchange.records().get(segment))
        .filter_map(composite_curve_segment_parameters)
        .filter_map(|parameters| parameters.get(2).and_then(Value::reference))
        .filter_map(|curve| curve_carrier_record(curve, exchange))
}

type CompositeCurveData = (Vec<(u64, CompositeCurveSegment)>, Option<bool>);

fn composite_curve(
    record: &RawRecord,
    exchange: &Exchange,
    decoded: &CarrierIndex,
) -> Option<CompositeCurveData> {
    let (parameters, offset) = composite_curve_parameters(record)?;
    let values = parameters.get(offset).and_then(Value::list)?;
    let mut segments = Vec::new();
    for value in values {
        let segment = (|| {
            let id = value.reference()?;
            let record = exchange.records().get(id)?;
            let parameters = composite_curve_segment_parameters(record)?;
            let transition = match parameters.first()?.enumeration()? {
                "DISCONTINUOUS" => CompositeCurveTransition::Discontinuous,
                "CONTINUOUS" => CompositeCurveTransition::Continuous,
                "CONTSAMEGRADIENT" => CompositeCurveTransition::ContSameGradient,
                "CONTSAMEGRADIENTSAMECURVATURE" => {
                    CompositeCurveTransition::ContSameGradientSameCurvature
                }
                _ => return None,
            };
            let curve_step = parameters.get(2)?.reference()?;
            let curve_step = curve_carrier_record(curve_step, exchange)?;
            decoded.curves.contains_key(&curve_step).then_some((
                id,
                CompositeCurveSegment {
                    curve: CurveId::from(ids::data(kind!("curve"), curve_step)),
                    same_sense: parameters.get(1)?.logical()?,
                    transition,
                },
            ))
        })()?;
        segments.push(segment);
    }
    let self_intersect = parameters
        .get(offset.checked_add(1)?)
        .and_then(|value| logical_value(value).ok())?;
    Some((segments, self_intersect))
}

fn composite_curve_parameters(record: &RawRecord) -> Option<(&[Value], usize)> {
    ["COMPOSITE_CURVE", "BOUNDARY_CURVE", "OUTER_BOUNDARY_CURVE"]
        .into_iter()
        .find_map(|name| {
            record.partial(name).map(|partial| {
                (
                    partial.parameters.as_slice(),
                    usize::from(record.partials.len() == 1),
                )
            })
        })
}

fn composite_curve_segment_parameters(record: &RawRecord) -> Option<&[Value]> {
    record
        .partial("COMPOSITE_CURVE_SEGMENT")
        .map(|partial| partial.parameters.as_slice())
}

fn boundary_pcurve_steps(
    boundary: u64,
    support: u64,
    exchange: &Exchange,
) -> impl Iterator<Item = u64> + '_ {
    exchange
        .records()
        .get(boundary)
        .and_then(composite_curve_parameters)
        .and_then(|(parameters, offset)| parameters.get(offset))
        .and_then(Value::list)
        .into_iter()
        .flatten()
        .filter_map(Value::reference)
        .filter_map(|segment| exchange.records().get(segment))
        .filter_map(composite_curve_segment_parameters)
        .filter_map(|parameters| parameters.get(2).and_then(Value::reference))
        .filter_map(|curve| exchange.records().get(curve))
        .filter(|curve| is_surface_curve_record(curve))
        .flat_map(listed_pcurves)
        .filter(move |pcurve| {
            exchange
                .records()
                .get(*pcurve)
                .and_then(|record| named_parameter(record, "PCURVE", 1))
                .and_then(Value::reference)
                == Some(support)
        })
}

fn logical_value(value: &Value) -> Result<Option<bool>, ()> {
    match value {
        Value::Enumeration(value) if value == "T" => Ok(Some(true)),
        Value::Enumeration(value) if value == "F" => Ok(Some(false)),
        Value::Enumeration(value) if value == "U" => Ok(None),
        _ => Err(()),
    }
}

fn periodic_value(
    value: Option<&Value>,
    field: &str,
    record_id: u64,
    losses: &mut Vec<LossNote>,
) -> Option<bool> {
    let value = value.and_then(|value| logical_value(value).ok())?;
    match value {
        Some(value) => Some(value),
        None => {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "{field} #{record_id} has UNKNOWN periodicity; decoded as non-periodic"
            )));
            Some(false)
        }
    }
}

pub(super) fn coordinate_rows(record: &RawRecord, scale: f64) -> Option<Vec<FinitePoint3>> {
    record
        .partials
        .iter()
        .flat_map(|partial| partial.parameters.iter())
        .filter_map(ValueExt::list)
        .find_map(|rows| {
            rows.iter()
                .map(|row| {
                    let values = row.list()?;
                    if values.len() != 3 {
                        return None;
                    }
                    let point = Point3::new(
                        values[0].number()? * scale,
                        values[1].number()? * scale,
                        values[2].number()? * scale,
                    );
                    FinitePoint3::new(point)
                })
                .collect::<Option<Vec<_>>>()
                .filter(|vertices| !vertices.is_empty())
        })
}

fn named_coordinates(
    record: &RawRecord,
    name: &str,
    index: usize,
    scale: f64,
) -> Option<FinitePoint3> {
    let [x, y, z] = fixed_numbers(named_parameter(record, name, index))?;
    FinitePoint3::new(Point3::new(x * scale, y * scale, z * scale))
}

fn apll_point_coordinates(
    record: &RawRecord,
    point_type: &str,
    scale: f64,
) -> Option<FinitePoint3> {
    let values = if record.partials.len() == 1 {
        named_parameter(record, point_type, 1).and_then(Value::list)
    } else {
        [
            ("CARTESIAN_POINT", 0),
            ("CARTESIAN_POINT", 1),
            (point_type, 0),
            (point_type, 1),
        ]
        .into_iter()
        .find_map(|(name, index)| named_parameter(record, name, index).and_then(Value::list))
    }?;
    if values.len() != 3 {
        return None;
    }
    let point = Point3::new(
        values[0].number()? * scale,
        values[1].number()? * scale,
        values[2].number()? * scale,
    );
    FinitePoint3::new(point)
}

fn coordinates_cause(value: Option<&Value>) -> Cause {
    match value.and_then(Value::list) {
        Some(values)
            if (1..=3).contains(&values.len())
                && values.iter().all(|value| value.number().is_some()) =>
        {
            Cause::Undecoded
        }
        _ => Cause::Unreadable,
    }
}

fn fixed_numbers<const N: usize>(value: Option<&Value>) -> Option<[f64; N]> {
    let values = value?.list()?;
    if values.len() != N {
        return None;
    }
    let mut numbers = [0.0; N];
    for (number, value) in numbers.iter_mut().zip(values) {
        *number = value.number()?;
    }
    Some(numbers)
}

fn vector3(value: Option<&Value>, scale: f64) -> Option<Vector3> {
    let [x, y, z] = fixed_numbers(value)?;
    Some(Vector3::new(x * scale, y * scale, z * scale))
}

#[derive(Clone, Copy)]
enum DefaultNurbsKnotKind {
    Uniform,
    QuasiUniform,
    Bezier,
}

pub(super) struct NurbsCurveDefinition {
    pub(super) degree: u32,
    pub(super) control_points: Vec<u64>,
    pub(super) knots: KnotVector,
    pub(super) weights: Option<Vec<f64>>,
    pub(super) periodic: bool,
}

pub(super) fn nurbs_curve_definition(
    id: u64,
    record: &RawRecord,
    losses: &mut Vec<LossNote>,
    periodicity_field: &str,
) -> Option<NurbsCurveDefinition> {
    let (base, offset) = if record.partials.len() > 1 {
        (record.partial("B_SPLINE_CURVE")?, 0)
    } else {
        let base = [
            "B_SPLINE_CURVE_WITH_KNOTS",
            "UNIFORM_CURVE",
            "QUASI_UNIFORM_CURVE",
            "BEZIER_CURVE",
        ]
        .into_iter()
        .find_map(|name| record.partial(name))?;
        (base, 1)
    };
    let degree = base
        .parameters
        .get(offset)
        .and_then(Value::integer)
        .and_then(|degree| u32::try_from(degree).ok())?;
    let control_points = references(base.parameters.get(offset.checked_add(1)?)?)?;
    if usize::try_from(degree)
        .ok()
        .is_none_or(|degree| degree >= control_points.len())
    {
        return None;
    }
    let periodic = periodic_value(
        offset
            .checked_add(3)
            .and_then(|index| base.parameters.get(index)),
        periodicity_field,
        id,
        losses,
    )?;
    let degree_usize = usize::try_from(degree).ok()?;
    let expected_knots = control_points
        .len()
        .checked_add(degree_usize)
        .and_then(|count| count.checked_add(1))?;
    let knots = if let Some(knot_leaf) = record.partial("B_SPLINE_CURVE_WITH_KNOTS") {
        let tail = knot_leaf.parameters.len().checked_sub(3)?;
        expand_knots(
            knot_leaf.parameters.get(tail)?,
            knot_leaf.parameters.get(tail.checked_add(1)?)?,
            expected_knots,
        )?
    } else {
        let kind = if record.partial("UNIFORM_CURVE").is_some() {
            DefaultNurbsKnotKind::Uniform
        } else if record.partial("QUASI_UNIFORM_CURVE").is_some() {
            DefaultNurbsKnotKind::QuasiUniform
        } else if record.partial("BEZIER_CURVE").is_some() {
            DefaultNurbsKnotKind::Bezier
        } else {
            return None;
        };
        default_nurbs_knots(control_points.len(), degree, kind)?
    };
    if knots.len() != expected_knots {
        return None;
    }
    let weights = if let Some(leaf) = record.partial("RATIONAL_B_SPLINE_CURVE") {
        Some(numbers(leaf.parameters.first()?)?)
    } else {
        None
    };
    Some(NurbsCurveDefinition {
        degree,
        control_points,
        knots,
        weights,
        periodic,
    })
}

fn default_nurbs_knots(
    control_point_count: usize,
    degree: u32,
    kind: DefaultNurbsKnotKind,
) -> Option<KnotVector> {
    let degree = usize::try_from(degree).ok()?;
    let expected = control_point_count
        .checked_add(degree)
        .and_then(|count| count.checked_add(1))?;
    let mut knots = Vec::new();
    match kind {
        DefaultNurbsKnotKind::Uniform => {
            for index in 0..expected {
                let index = cadmpeg_core::convert::f64_from_index(index)?;
                let degree = cadmpeg_core::convert::f64_from_index(degree)?;
                let knot = FiniteReal::new(index - degree)?;
                knots.push(knot.get());
            }
        }
        DefaultNurbsKnotKind::QuasiUniform => {
            let distinct_count = control_point_count
                .checked_sub(degree)
                .and_then(|count| count.checked_add(1))?;
            for index in 0..distinct_count {
                let multiplicity = if index == 0 || index.checked_add(1) == Some(distinct_count) {
                    degree.checked_add(1)?
                } else {
                    1
                };
                let knot = FiniteReal::new(cadmpeg_core::convert::f64_from_index(index)?)?;
                for _ in 0..multiplicity {
                    knots.push(knot.get());
                }
            }
        }
        DefaultNurbsKnotKind::Bezier => {
            if degree == 0 {
                return None;
            }
            let segment_count = control_point_count.checked_sub(1)?;
            if segment_count.checked_rem(degree) != Some(0) {
                return None;
            }
            let segment_count = segment_count.checked_div(degree)?;
            let distinct_count = segment_count.checked_add(1)?;
            for index in 0..distinct_count {
                let multiplicity = if index == 0 || index.checked_add(1) == Some(distinct_count) {
                    degree.checked_add(1)?
                } else {
                    degree
                };
                let knot = FiniteReal::new(cadmpeg_core::convert::f64_from_index(index)?)?;
                for _ in 0..multiplicity {
                    knots.push(knot.get());
                }
            }
        }
    }
    if knots.len() != expected {
        return None;
    }
    KnotVector::new(knots).ok()
}

fn resolve_nurbs_curve<P: Copy, T, E>(
    id: u64,
    record: &RawRecord,
    points: &BTreeMap<u64, P>,
    label: &str,
    losses: &mut Vec<LossNote>,
    build: impl FnOnce(u32, KnotVector, Vec<P>, Option<Vec<f64>>, bool) -> Result<T, E>,
) -> Option<Result<T, E>> {
    let definition = nurbs_curve_definition(id, record, losses, label)?;
    let control_points = definition
        .control_points
        .into_iter()
        .map(|id| points.get(&id).copied())
        .collect::<Option<Vec<_>>>()?;
    Some(build(
        definition.degree,
        definition.knots,
        control_points,
        definition.weights,
        definition.periodic,
    ))
}

fn nurbs_curve(
    id: u64,
    record: &RawRecord,
    points: &BTreeMap<u64, FinitePoint3>,
    losses: &mut Vec<LossNote>,
    rejected: &mut Option<String>,
) -> Option<NurbsCurve> {
    match resolve_nurbs_curve(
        id,
        record,
        points,
        "B_SPLINE_CURVE",
        losses,
        NurbsCurve::from_lanes,
    )? {
        Ok(curve) => Some(curve),
        Err(error) => {
            *rejected = Some(error.to_string());
            None
        }
    }
}

fn nurbs_pcurve(
    id: u64,
    record: &RawRecord,
    points: &BTreeMap<u64, Point2>,
    losses: &mut Vec<LossNote>,
) -> Option<PcurveGeometry> {
    match resolve_nurbs_curve(
        id,
        record,
        points,
        "B_SPLINE_CURVE pcurve",
        losses,
        PcurveNurbs::from_lanes,
    )? {
        Ok(nurbs) => Some(PcurveGeometry::Nurbs { nurbs }),
        Err(error) => {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "B_SPLINE_CURVE pcurve #{id} is not a pcurve carrier: {error}"
            )));
            None
        }
    }
}

#[derive(Clone, Copy)]
struct PcurveSources<'a> {
    points: &'a BTreeMap<u64, Point2>,
    vectors: &'a BTreeMap<u64, Point2>,
    placements: &'a BTreeMap<u64, (Point2, HypotDirection2, HypotDirection2)>,
    transformations: &'a BTreeMap<u64, Transform2>,
    angle_scale: f64,
}

fn decode_pcurve_geometry(
    id: u64,
    exchange: &Exchange,
    sources: PcurveSources<'_>,
    losses: &mut Vec<LossNote>,
    active: &mut BTreeSet<u64>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(PcurveGeometry, BTreeSet<u64>)>, CodecError> {
    let PcurveSources {
        points,
        vectors,
        placements,
        transformations,
        angle_scale,
    } = sources;
    if active.contains(&id) {
        return Ok(None);
    }
    let _depth = ctx.enter_nested("step_pcurve_geometry_walk")?;
    active.insert(id);
    let result = (|| -> Result<Option<_>, CodecError> {
        let record = geometry_or_none!(exchange.records().get(id));
        let mut records = BTreeSet::new();
        records.insert(id);
        let geometry = if record.has_any_partial(&[
            "B_SPLINE_CURVE_WITH_KNOTS",
            "UNIFORM_CURVE",
            "QUASI_UNIFORM_CURVE",
            "BEZIER_CURVE",
        ]) {
            geometry_or_none!(nurbs_pcurve(id, record, points, losses))
        } else {
            let curve_type = geometry_or_none!(entity_type(
                record,
                &[
                    "LINE",
                    "CIRCLE",
                    "ELLIPSE",
                    "PARABOLA",
                    "HYPERBOLA",
                    "POLYLINE",
                    "CURVE_REPLICA",
                    "TRIMMED_CURVE",
                    "OFFSET_CURVE_2D",
                    "UNIFORM_CURVE",
                    "QUASI_UNIFORM_CURVE",
                    "BEZIER_CURVE",
                ],
            ));
            match curve_type {
                "LINE" => {
                    let origin = geometry_or_none!(named_parameter(record, "LINE", 1)
                        .and_then(Value::reference)
                        .and_then(|point| points.get(&point).copied()));
                    let direction = geometry_or_none!(named_parameter(record, "LINE", 2)
                        .and_then(Value::reference)
                        .and_then(|vector| vectors.get(&vector).copied()));
                    PcurveGeometry::Line(geometry_or_none!(
                        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(origin, direction).ok()
                    ))
                }
                "CIRCLE" => {
                    let placement = geometry_or_none!(
                        named_parameter(record, "CIRCLE", 1).and_then(Value::reference)
                    );
                    let (center, x_axis, y_axis) =
                        geometry_or_none!(placements.get(&placement).copied());
                    let radius = geometry_or_none!(
                        named_parameter(record, "CIRCLE", 2).and_then(Value::number)
                    );
                    records.insert(placement);
                    PcurveGeometry::Circle(geometry_or_none!(
                        cadmpeg_ir::geometry::pcurve::CirclePcurve::from_parts(
                            geometry_or_none!(cadmpeg_ir::scalar::FinitePoint2::new(center)),
                            cadmpeg_ir::scalar::FinitePoint2::from(x_axis),
                            cadmpeg_ir::scalar::FinitePoint2::from(y_axis),
                            geometry_or_none!(PositiveReal::new(radius)),
                        )
                    ))
                }
                "ELLIPSE" => {
                    let placement = geometry_or_none!(
                        named_parameter(record, "ELLIPSE", 1).and_then(Value::reference)
                    );
                    let (center, x_axis, y_axis) =
                        geometry_or_none!(placements.get(&placement).copied());
                    let major_radius = geometry_or_none!(
                        named_parameter(record, "ELLIPSE", 2).and_then(Value::number)
                    );
                    let minor_radius = geometry_or_none!(
                        named_parameter(record, "ELLIPSE", 3).and_then(Value::number)
                    );
                    records.insert(placement);
                    PcurveGeometry::Ellipse(geometry_or_none!(
                        cadmpeg_ir::geometry::pcurve::EllipsePcurve::from_parts(
                            geometry_or_none!(cadmpeg_ir::scalar::FinitePoint2::new(center)),
                            cadmpeg_ir::scalar::FinitePoint2::from(x_axis),
                            cadmpeg_ir::scalar::FinitePoint2::from(y_axis),
                            geometry_or_none!(PositiveReal::new(major_radius)),
                            geometry_or_none!(PositiveReal::new(minor_radius)),
                        )
                    ))
                }
                "PARABOLA" => {
                    let placement = geometry_or_none!(
                        named_parameter(record, "PARABOLA", 1).and_then(Value::reference)
                    );
                    let (vertex, x_axis, y_axis) =
                        geometry_or_none!(placements.get(&placement).copied());
                    let focal_distance = geometry_or_none!(
                        named_parameter(record, "PARABOLA", 2).and_then(Value::number)
                    );
                    records.insert(placement);
                    PcurveGeometry::Parabola(geometry_or_none!(
                        cadmpeg_ir::geometry::pcurve::ParabolaPcurve::with_curve_parameter(
                            vertex,
                            cadmpeg_ir::scalar::FinitePoint2::from(x_axis).get(),
                            cadmpeg_ir::scalar::FinitePoint2::from(y_axis).get(),
                            focal_distance,
                        )
                        .ok()
                    ))
                }
                "HYPERBOLA" => {
                    let placement = geometry_or_none!(
                        named_parameter(record, "HYPERBOLA", 1).and_then(Value::reference)
                    );
                    let (center, x_axis, y_axis) =
                        geometry_or_none!(placements.get(&placement).copied());
                    let major_radius = geometry_or_none!(
                        named_parameter(record, "HYPERBOLA", 2).and_then(Value::number)
                    );
                    let minor_radius = geometry_or_none!(
                        named_parameter(record, "HYPERBOLA", 3).and_then(Value::number)
                    );
                    records.insert(placement);
                    PcurveGeometry::Hyperbola(geometry_or_none!(
                        cadmpeg_ir::geometry::pcurve::HyperbolaPcurve::from_parts(
                            geometry_or_none!(cadmpeg_ir::scalar::FinitePoint2::new(center)),
                            cadmpeg_ir::scalar::FinitePoint2::from(x_axis),
                            cadmpeg_ir::scalar::FinitePoint2::from(y_axis),
                            geometry_or_none!(PositiveReal::new(major_radius)),
                            geometry_or_none!(PositiveReal::new(minor_radius)),
                        )
                    ))
                }
                "POLYLINE" => geometry_or_none!(polyline_pcurve(id, record, points, losses)),
                "CURVE_REPLICA" => {
                    let basis_id = geometry_or_none!(
                        named_parameter(record, "CURVE_REPLICA", 1).and_then(Value::reference)
                    );
                    let operator_id =
                        geometry_or_none!(
                            named_parameter(record, "CURVE_REPLICA", 2).and_then(Value::reference)
                        );
                    let (basis, basis_records) = geometry_or_none!(decode_pcurve_geometry(
                        basis_id, exchange, sources, losses, active, ctx,
                    )?);
                    let transform = geometry_or_none!(transformations.get(&operator_id).copied());
                    for record in basis_records {
                        records.insert(record);
                    }
                    records.insert(operator_id);

                    PcurveGeometry::Transformed(geometry_or_none!(
                        cadmpeg_ir::geometry::pcurve::PlacedPcurve::try_new(
                            Box::new(basis),
                            transform
                        )
                        .ok()
                    ))
                }
                "TRIMMED_CURVE" => {
                    let basis_id = geometry_or_none!(
                        named_parameter(record, "TRIMMED_CURVE", 1).and_then(Value::reference)
                    );
                    let sense = geometry_or_none!(
                        named_parameter(record, "TRIMMED_CURVE", 4).and_then(Value::logical)
                    );
                    let (basis, basis_records) = geometry_or_none!(decode_pcurve_geometry(
                        basis_id, exchange, sources, losses, active, ctx,
                    )?);
                    let scale = if pcurve_has_angular_parameterization(&basis) {
                        angle_scale
                    } else {
                        1.0
                    };
                    let (start, first) =
                        geometry_or_none!(pcurve_trim(record, 2, &basis, points, scale, ctx)?);
                    let (end, second) =
                        geometry_or_none!(pcurve_trim(record, 3, &basis, points, scale, ctx)?);
                    for code in BTreeSet::from([first, second]).into_iter().flatten() {
                        losses.push(code.note(format!(
                            "TRIMMED_CURVE #{id} of a parameter space has a trim that its master_representation does not state as preferred"
                        )));
                    }
                    for record in basis_records {
                        records.insert(record);
                    }
                    let (parameter_range, same_sense) =
                        trimmed_pcurve_parameterization(&basis, start, end, sense);

                    PcurveGeometry::Trimmed(geometry_or_none!(
                        cadmpeg_ir::geometry::pcurve::TrimmedPcurve::try_new(
                            parameter_range,
                            same_sense,
                            Box::new(basis)
                        )
                        .ok()
                    ))
                }
                "OFFSET_CURVE_2D" => {
                    let basis_id =
                        geometry_or_none!(named_parameter(record, "OFFSET_CURVE_2D", 1)
                            .and_then(Value::reference));
                    let distance = geometry_or_none!(named_parameter(record, "OFFSET_CURVE_2D", 2)
                        .and_then(Value::number)
                        .and_then(FiniteReal::new));
                    geometry_or_none!(
                        named_parameter(record, "OFFSET_CURVE_2D", 3).and_then(Value::logical)
                    );
                    let (basis, basis_records) = geometry_or_none!(decode_pcurve_geometry(
                        basis_id, exchange, sources, losses, active, ctx,
                    )?);
                    for record in basis_records {
                        records.insert(record);
                    }
                    let distance = if crate::geometry::pcurve_record_runs_back(&basis) {
                        distance.negated()
                    } else {
                        distance
                    };

                    PcurveGeometry::Offset(geometry_or_none!(
                        cadmpeg_ir::geometry::pcurve::OffsetPcurve::from_finite_parts(
                            distance,
                            Box::new(basis)
                        )
                        .ok()
                    ))
                }
                _ => return Ok(None),
            }
        };
        Ok(Some((geometry, records)))
    })();
    active.remove(&id);
    result
}

/// The parameter of the trim at `index` of a planar `TRIMMED_CURVE`, and the
/// loss where it is not the form that `master_representation` prefers.
fn pcurve_trim(
    record: &RawRecord,
    index: usize,
    basis: &PcurveGeometry,
    points: &BTreeMap<u64, Point2>,
    scale: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(f64, Option<StepLossCode>)>, CodecError> {
    let Some(value) = named_parameter(record, "TRIMMED_CURVE", index) else {
        return Ok(None);
    };
    let (raw_parameter, point_value) = trim_selectors(value);
    let raw_parameter = raw_parameter
        .and_then(ValueExt::typed_number)
        .and_then(FiniteReal::new);
    let parameter = raw_parameter
        .map(|parameter| parameter.get() * scale)
        .filter(|parameter| parameter.is_finite());
    let point = point_value.and_then(ValueExt::reference);
    let at_point = || match point.and_then(|point| points.get(&point)) {
        Some(point) => pcurve_parameter_at_point(ctx, basis, *point),
        None => Ok(None),
    };
    let master = named_parameter(record, "TRIMMED_CURVE", 5).and_then(Value::enumeration);
    let cartesian = prefers_cartesian_trim(master);
    let preferred = if cartesian { at_point()? } else { parameter };
    let absent = !matches!(master, Some("PARAMETER" | "CARTESIAN" | "UNSPECIFIED"));
    let assumed = absent.then_some(StepLossCode::TrimSelectorAssumed);
    if let Some(preferred) = preferred {
        return Ok(Some((preferred, assumed)));
    }
    let other = if cartesian { parameter } else { at_point()? };
    let stated = if cartesian {
        point.is_some()
    } else {
        raw_parameter.is_some()
    };
    let loss = match master {
        _ if stated => Some(StepLossCode::TrimSelectorAssumed),
        Some("PARAMETER" | "CARTESIAN") => Some(StepLossCode::DecodeWarning),
        _ => assumed,
    };
    Ok(other.map(|other| (other, loss)))
}

/// The parameter of `point` on a line, a circle or an ellipse, in radians on
/// the last two.
fn pcurve_parameter_at_point(
    ctx: &DecodeContext<'_>,
    basis: &PcurveGeometry,
    point: Point2,
) -> Result<Option<f64>, CodecError> {
    let along = |origin: Point2, axis: &Point2| {
        (point.u - origin.u) * axis.u + (point.v - origin.v) * axis.v
    };
    let parameter = match basis {
        PcurveGeometry::Line(line) => {
            let direction = line.direction().as_raw();
            let squared = direction.u * direction.u + direction.v * direction.v;
            along(line.origin().get(), direction) / squared
        }
        PcurveGeometry::Circle(circle) => {
            let center = circle.center().get();
            along(center, &circle.y_axis().get()).atan2(along(center, &circle.x_axis().get()))
        }
        PcurveGeometry::Ellipse(ellipse) => {
            let center = ellipse.center().get();
            let major = along(center, &ellipse.x_axis().get()) / ellipse.major_radius().get();
            let minor = along(center, &ellipse.y_axis().get()) / ellipse.minor_radius().get();
            minor.atan2(major)
        }
        _ => return Ok(None),
    };
    if !parameter.is_finite() {
        return Ok(None);
    }
    let evaluated = match cadmpeg_ir::eval::decode::pcurve_uv(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Decode(ctx),
        basis,
        parameter,
    ) {
        Ok(point) => point.get(),
        Err(cadmpeg_ir::eval::EvaluationFailure::ResourceLimit(limit)) => {
            return Err(CodecError::ResourceLimit(limit));
        }
        Err(_) => return Ok(None),
    };
    let error = (evaluated.u - point.u).hypot(evaluated.v - point.v);
    let scale = point.u.abs().max(point.v.abs()).max(1.0);
    Ok((error <= EPS_GEOMETRY_READ_GEOMETRY * scale).then_some(parameter))
}

fn trimmed_pcurve_parameterization(
    geometry: &PcurveGeometry,
    start: f64,
    end: f64,
    sense: bool,
) -> ([f64; 2], bool) {
    let ([start, end], sense) = kept_pcurve_trim(geometry, [start, end], sense);
    directed_parameter_range(pcurve_periodic_domain(geometry), start, end, sense)
}

fn kept_pcurve_trim(basis: &PcurveGeometry, trim: [f64; 2], sense: bool) -> ([f64; 2], bool) {
    match basis {
        PcurveGeometry::Offset(offset) => kept_pcurve_trim(offset.basis(), trim, sense),
        PcurveGeometry::Transformed(placed) => kept_pcurve_trim(placed.basis(), trim, sense),
        PcurveGeometry::Trimmed(trimmed) => {
            let [low, high] = trimmed.parameter_range().endpoints();
            if trimmed.same_sense() {
                (trim.map(|parameter| low + parameter), sense)
            } else {
                (trim.map(|parameter| high - parameter), !sense)
            }
        }
        _ => (trim, sense),
    }
}

fn pcurve_periodic_domain(geometry: &PcurveGeometry) -> Option<[f64; 2]> {
    match geometry {
        PcurveGeometry::Circle(_) | PcurveGeometry::Ellipse(_) | PcurveGeometry::Harmonic(_) => {
            Some([0.0, std::f64::consts::TAU])
        }
        PcurveGeometry::Nurbs { nurbs } if nurbs.periodic() => {
            knot_domain(nurbs.degree(), nurbs.knots(), nurbs.pole_rows().count())
        }
        PcurveGeometry::PolarNurbs { nurbs } if nurbs.periodic() => {
            knot_domain(nurbs.degree(), nurbs.knots(), nurbs.pole_rows().count())
        }
        PcurveGeometry::Offset(offset_pcurve) => {
            let basis = offset_pcurve.basis();
            pcurve_periodic_domain(basis)
        }
        PcurveGeometry::Transformed(placed) => pcurve_periodic_domain(placed.basis()),
        _ => None,
    }
}

fn shift_periodic_parameter(value: f64, [lower, upper]: [f64; 2]) -> f64 {
    let period = upper - lower;
    if period.is_finite() {
        value + period
    } else {
        upper + (value - lower)
    }
}

struct SurfaceScaleLookup<'a> {
    ir: &'a CadIr,
    index: &'a mut SurfaceScaleIndex,
}

#[derive(Default)]
struct SurfaceScaleIndex {
    curves: usize,
    surfaces: usize,
    definitions: usize,
    first_curves: HashMap<CurveId, usize>,
    first_surfaces: HashMap<SurfaceId, usize>,
    owners: HashMap<ProceduralSurfaceId, Option<()>>,
    constructions: HashMap<SurfaceId, Vec<ProceduralSurfaceId>>,
    records: HashMap<ProceduralSurfaceId, Vec<usize>>,
}

impl SurfaceScaleIndex {
    fn extend(&mut self, ir: &CadIr) {
        for curve in ir.geometry.curves.get(self.curves..).unwrap_or(&[]) {
            self.first_curves
                .entry(curve.id.clone())
                .or_insert(self.curves);
            let Some(next) = self.curves.checked_add(1) else {
                break;
            };
            self.curves = next;
        }
        for surface in ir.geometry.surfaces.get(self.surfaces..).unwrap_or(&[]) {
            self.first_surfaces
                .entry(surface.id.clone())
                .or_insert(self.surfaces);
            if let Some(id) = surface.geometry.procedural_construction() {
                cadmpeg_core::decode::insert_unique(&mut self.owners, id.clone(), ());
                self.constructions
                    .entry(surface.id.clone())
                    .or_default()
                    .push(id.clone());
            }
            let Some(next) = self.surfaces.checked_add(1) else {
                break;
            };
            self.surfaces = next;
        }
        for record in ir
            .geometry
            .procedural_surfaces
            .get(self.definitions..)
            .unwrap_or(&[])
        {
            self.records
                .entry(record.id.clone())
                .or_default()
                .push(self.definitions);
            let Some(next) = self.definitions.checked_add(1) else {
                break;
            };
            self.definitions = next;
        }
    }

    fn unique(&self, surface: &SurfaceId) -> Option<usize> {
        let mut records = self
            .constructions
            .get(surface)?
            .iter()
            .filter(|id| self.owners.get(*id) == Some(&Some(())))
            .filter_map(|id| self.records.get(id))
            .flatten();
        let first = *records.next()?;
        records.next().is_none().then_some(first)
    }
}

fn procedural_surface_parameter_scales(
    lookup: &mut SurfaceScaleLookup<'_>,
    surface_id: &SurfaceId,
    geometry: &SurfaceGeometry,
    length_scale: f64,
    angle_scale: f64,
    source_curve_parameter_scales: &CurveParameterScales,
    ctx: &DecodeContext<'_>,
) -> Result<Option<[f64; 2]>, CodecError> {
    let _depth = ctx.enter_nested("step_surface_parameter_scale_walk")?;

    let mut active = BTreeSet::new();
    let mut surface_id = surface_id;
    let mut geometry = geometry;
    loop {
        if active.contains(surface_id) {
            return Ok(None);
        }
        let key = surface_id.as_str().to_string();
        let key = geometry_or_none!(SurfaceId::mint(key).ok());
        active.insert(key);
        match surface_geometry_parameter_scales(
            lookup,
            surface_id,
            geometry.solved(),
            length_scale,
            angle_scale,
            source_curve_parameter_scales,
            ctx,
        )? {
            SurfaceScaleStep::Value(scales) => return Ok(scales),
            SurfaceScaleStep::Support(support) => {
                let Some(carrier) = lookup
                    .index
                    .first_surfaces
                    .get(support)
                    .map(|&i| &lookup.ir.geometry.surfaces[i])
                else {
                    return Ok(None);
                };
                surface_id = support;
                geometry = &carrier.geometry;
            }
        }
    }
}

fn copied_surface(support: Option<&SolvedSurfaceGeometry>) -> SolvedSurfaceGeometry {
    support
        .cloned()
        .unwrap_or(SolvedSurfaceGeometry::Unknown { record: None })
}

enum SurfaceScaleStep<'a> {
    Value(Option<[f64; 2]>),
    Support(&'a SurfaceId),
}

fn surface_geometry_parameter_scales<'a>(
    lookup: &mut SurfaceScaleLookup<'a>,
    surface_id: &SurfaceId,
    geometry: Option<&SolvedSurfaceGeometry>,
    length_scale: f64,
    angle_scale: f64,
    source_curve_parameter_scales: &CurveParameterScales,
    ctx: &DecodeContext<'_>,
) -> Result<SurfaceScaleStep<'a>, CodecError> {
    let _depth = ctx.enter_nested("step_surface_geometry_scale_walk")?;
    let geometry = geometry.map(SolvedSurfaceGeometry::unplaced);
    let scales = match geometry {
        Some(SolvedSurfaceGeometry::Plane(_)) => Some([length_scale, length_scale]),
        Some(SolvedSurfaceGeometry::Cylinder(_) | SolvedSurfaceGeometry::Cone(_)) => {
            Some([angle_scale, length_scale])
        }
        Some(SolvedSurfaceGeometry::Sphere(_) | SolvedSurfaceGeometry::Torus(_)) => {
            Some([angle_scale, angle_scale])
        }
        Some(SolvedSurfaceGeometry::Nurbs(_)) => Some([1.0, 1.0]),
        None | Some(SolvedSurfaceGeometry::Unknown { .. }) => {
            lookup.index.extend(lookup.ir);
            let Some(procedural) = lookup
                .index
                .unique(surface_id)
                .map(|i| &lookup.ir.geometry.procedural_surfaces[i])
            else {
                return Ok(SurfaceScaleStep::Value(None));
            };
            if let Some(support) = procedural_surface_support(procedural.definition()) {
                return Ok(SurfaceScaleStep::Support(support));
            }
            return procedural_definition_parameter_scales(
                lookup.ir,
                lookup.index,
                procedural.definition(),
                length_scale,
                angle_scale,
                source_curve_parameter_scales,
                ctx,
            )
            .map(SurfaceScaleStep::Value);
        }
        Some(SolvedSurfaceGeometry::Transformed(_) | SolvedSurfaceGeometry::Polygonal(_)) => None,
    };
    Ok(SurfaceScaleStep::Value(scales))
}

fn procedural_surface_support(definition: &ProceduralSurfaceDefinition) -> Option<&SurfaceId> {
    match definition {
        ProceduralSurfaceDefinition::Offset(payload) => Some(payload.support()),
        ProceduralSurfaceDefinition::ParallelOffset(payload) => Some(payload.support()),
        ProceduralSurfaceDefinition::Subset(payload) => Some(payload.support()),
        ProceduralSurfaceDefinition::SubSurface(payload) => Some(payload.support()),
        ProceduralSurfaceDefinition::CurveBounded { support, .. } => Some(support),
        ProceduralSurfaceDefinition::Replica { source, .. } => Some(source),
        _ => None,
    }
}

fn procedural_definition_parameter_scales(
    ir: &CadIr,
    index: &mut SurfaceScaleIndex,
    definition: &ProceduralSurfaceDefinition,
    length_scale: f64,
    angle_scale: f64,
    source_curve_parameter_scales: &CurveParameterScales,
    ctx: &DecodeContext<'_>,
) -> Result<Option<[f64; 2]>, CodecError> {
    match definition {
        ProceduralSurfaceDefinition::Extrusion(definition_payload) => {
            let directrix = definition_payload.directrix();
            Ok(Some([
                geometry_or_none!(directrix_parameter_scale(
                    ir,
                    index,
                    directrix,
                    length_scale,
                    angle_scale,
                    source_curve_parameter_scales,
                    ctx,
                )?),
                1.0,
            ]))
        }
        ProceduralSurfaceDefinition::LinearSweep(definition_payload) => Ok(Some([
            geometry_or_none!(directrix_parameter_scale(
                ir,
                index,
                definition_payload.directrix(),
                length_scale,
                angle_scale,
                source_curve_parameter_scales,
                ctx,
            )?),
            1.0,
        ])),
        ProceduralSurfaceDefinition::AxisRevolution(definition_payload) => Ok(Some([
            angle_scale,
            geometry_or_none!(directrix_parameter_scale(
                ir,
                index,
                definition_payload.directrix(),
                length_scale,
                angle_scale,
                source_curve_parameter_scales,
                ctx,
            )?),
        ])),
        ProceduralSurfaceDefinition::Revolution(definition_payload) => {
            let directrix = geometry_or_none!(directrix_parameter_scale(
                ir,
                index,
                definition_payload.directrix(),
                length_scale,
                angle_scale,
                source_curve_parameter_scales,
                ctx,
            )?);
            Ok(Some(if *definition_payload.transposed() {
                [angle_scale, directrix]
            } else {
                [directrix, angle_scale]
            }))
        }
        ProceduralSurfaceDefinition::DegenerateTorus { .. } => Ok(Some([angle_scale, angle_scale])),
        _ => Ok(None),
    }
}

fn directrix_parameter_scale(
    ir: &CadIr,
    index: &mut SurfaceScaleIndex,
    curve_id: &CurveId,
    length_scale: f64,
    angle_scale: f64,
    source_curve_parameter_scales: &CurveParameterScales,
    ctx: &DecodeContext<'_>,
) -> Result<Option<f64>, CodecError> {
    if let Some(source_scale) =
        step_instance_id(curve_id.as_str()).and_then(|id| source_curve_parameter_scales.of(id))
    {
        return Ok(Some(source_scale));
    }
    index.extend(ir);
    index
        .first_curves
        .get(curve_id)
        .and_then(|&i| ir.geometry.curves.get(i))
        .and_then(|curve| curve.geometry.solved())
        .map_or(Ok(None), |solved| {
            directrix_geometry_parameter_scale(solved, length_scale, angle_scale, ctx)
        })
}

fn directrix_geometry_parameter_scale(
    geometry: &SolvedCurveGeometry,
    length_scale: f64,
    angle_scale: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<f64>, CodecError> {
    let _depth = ctx.enter_nested("step_directrix_geometry_scale_walk")?;
    match geometry {
        SolvedCurveGeometry::Transformed(placed) => {
            directrix_geometry_parameter_scale(placed.basis(), length_scale, angle_scale, ctx)
        }
        other => Ok(CurveParameterUnit::of_solved_curve(other)
            .map(|unit| unit.scale(length_scale, angle_scale))),
    }
}

fn polyline_lanes<P>(
    record: &RawRecord,
    point: impl Fn(u64) -> Option<P>,
) -> Option<(Vec<f64>, Vec<P>)> {
    let values = record.parameter(1).and_then(Value::list)?;
    let mut control_points = Vec::new();
    for value in values {
        control_points.push(value.reference().and_then(&point)?);
    }
    if control_points.len() < 2 {
        return None;
    }
    Some((index_knots(control_points.len()), control_points))
}

fn polyline_pcurve(
    id: u64,
    record: &RawRecord,
    points: &BTreeMap<u64, Point2>,
    losses: &mut Vec<LossNote>,
) -> Option<PcurveGeometry> {
    let (knots, control_points) = polyline_lanes(record, |id| points.get(&id).copied())?;
    match PcurveNurbs::from_lanes(1, knots, control_points, None, false) {
        Ok(nurbs) => Some(PcurveGeometry::Nurbs { nurbs }),
        Err(error) => {
            losses.push(StepLossCode::DecodeWarning.note(format!(
                "POLYLINE pcurve #{id} is not a pcurve carrier: {error}"
            )));
            None
        }
    }
}

fn polyline(
    record: &RawRecord,
    points: &BTreeMap<u64, FinitePoint3>,
    rejected: &mut Option<String>,
) -> Option<NurbsCurve> {
    let (knots, control_points) =
        polyline_lanes(record, |id| points.get(&id).copied().map(FinitePoint3::get))?;
    match cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(1, knots, control_points, None, false)
    {
        Ok(curve) => Some(curve),
        Err(error) => {
            *rejected = Some(error.to_string());
            None
        }
    }
}

fn nurbs_surface(
    id: u64,
    record: &RawRecord,
    points: &BTreeMap<u64, FinitePoint3>,
    losses: &mut Vec<LossNote>,
    rejected: &mut Option<String>,
) -> Option<NurbsSurface> {
    let (base, offset) = if record.partials.len() > 1 {
        (record.partial("B_SPLINE_SURFACE")?, 0)
    } else {
        let base = [
            "B_SPLINE_SURFACE_WITH_KNOTS",
            "UNIFORM_SURFACE",
            "QUASI_UNIFORM_SURFACE",
            "BEZIER_SURFACE",
        ]
        .into_iter()
        .find_map(|name| record.partial(name))?;
        (base, 1)
    };
    let u_degree = base
        .parameters
        .get(offset)
        .and_then(Value::integer)
        .and_then(|degree| u32::try_from(degree).ok())?;
    let v_degree = base
        .parameters
        .get(offset.checked_add(1)?)
        .and_then(Value::integer)
        .and_then(|degree| u32::try_from(degree).ok())?;
    let rows = base
        .parameters
        .get(offset.checked_add(2)?)
        .and_then(Value::list)?;
    if !rows.iter().all(|row| row.list().is_some()) {
        return None;
    }
    let u_count = u32::try_from(rows.len()).ok()?;
    let v_count = rows
        .first()
        .and_then(Value::list)
        .and_then(|row| u32::try_from(row.len()).ok())?;
    if v_count == 0
        || u_degree >= u_count
        || v_degree >= v_count
        || rows.iter().any(|row| {
            row.list()
                .is_none_or(|row| row.len() != cadmpeg_core::decode::index_from_u32(v_count))
        })
    {
        return None;
    }
    let mut control_points = Vec::new();
    for row in rows {
        let mut decoded_row = Vec::new();
        for value in row.list()? {
            let point = value
                .reference()
                .and_then(|id| points.get(&id).copied().map(FinitePoint3::get))?;
            decoded_row.push(point);
        }
        control_points.push(decoded_row);
    }
    let surface_name = [
        "B_SPLINE_SURFACE_WITH_KNOTS",
        "UNIFORM_SURFACE",
        "QUASI_UNIFORM_SURFACE",
        "BEZIER_SURFACE",
    ]
    .into_iter()
    .find(|name| record.partial(name).is_some())
    .unwrap_or("B_SPLINE_SURFACE");
    let u_periodic = periodic_value(
        offset
            .checked_add(4)
            .and_then(|index| base.parameters.get(index)),
        &format!("{surface_name} U direction"),
        id,
        losses,
    )?;
    let v_periodic = periodic_value(
        offset
            .checked_add(5)
            .and_then(|index| base.parameters.get(index)),
        &format!("{surface_name} V direction"),
        id,
        losses,
    )?;
    let expected_u = usize::try_from(u_count)
        .ok()
        .and_then(|count| {
            usize::try_from(u_degree)
                .ok()
                .and_then(|degree| count.checked_add(degree))
        })
        .and_then(|count| count.checked_add(1))?;
    let expected_v = usize::try_from(v_count)
        .ok()
        .and_then(|count| {
            usize::try_from(v_degree)
                .ok()
                .and_then(|degree| count.checked_add(degree))
        })
        .and_then(|count| count.checked_add(1))?;
    let (u_knots, v_knots) = if let Some(knot_leaf) = record.partial("B_SPLINE_SURFACE_WITH_KNOTS")
    {
        let tail = knot_leaf.parameters.len().checked_sub(5)?;
        (
            expand_knots(
                knot_leaf.parameters.get(tail)?,
                knot_leaf.parameters.get(tail.checked_add(2)?)?,
                expected_u,
            )?,
            expand_knots(
                knot_leaf.parameters.get(tail.checked_add(1)?)?,
                knot_leaf.parameters.get(tail.checked_add(3)?)?,
                expected_v,
            )?,
        )
    } else {
        let kind = if record.partial("UNIFORM_SURFACE").is_some() {
            DefaultNurbsKnotKind::Uniform
        } else if record.partial("QUASI_UNIFORM_SURFACE").is_some() {
            DefaultNurbsKnotKind::QuasiUniform
        } else if record.partial("BEZIER_SURFACE").is_some() {
            DefaultNurbsKnotKind::Bezier
        } else {
            return None;
        };
        (
            default_nurbs_knots(usize::try_from(u_count).ok()?, u_degree, kind)?,
            default_nurbs_knots(usize::try_from(v_count).ok()?, v_degree, kind)?,
        )
    };
    if u_knots.len() != expected_u || v_knots.len() != expected_v {
        return None;
    }
    let weights = if let Some(leaf) = record.partial("RATIONAL_B_SPLINE_SURFACE") {
        let rows = leaf.parameters.first().and_then(Value::list)?;
        let mut values = Vec::new();
        for row in rows {
            let mut decoded_row = Vec::new();
            for value in row.list()? {
                let number = value.number()?;
                decoded_row.push(number);
            }
            values.push(decoded_row);
        }
        Some(values)
    } else {
        None
    };
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(u_degree, u_knots, u_periodic),
        NurbsSurfaceAxis::new(v_degree, v_knots, v_periodic),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(control_points, weights),
        false,
    );
    match surface {
        Ok(surface) => Some(surface),
        Err(error) => {
            *rejected = Some(error.to_string());
            None
        }
    }
}

fn expand_knots(multiplicities: &Value, distinct: &Value, expected: usize) -> Option<KnotVector> {
    let multiplicities = multiplicities.list()?;
    let distinct = distinct.list()?;
    if multiplicities.len() != distinct.len() {
        return None;
    }
    let mut knots = Vec::new();
    for (multiplicity, knot) in multiplicities.iter().zip(distinct) {
        let count = multiplicity
            .integer()
            .and_then(|count| usize::try_from(count).ok())?;
        let knot = knot.number().and_then(FiniteReal::new)?;
        if count == 0
            || knots
                .len()
                .checked_add(count)
                .is_none_or(|len| len > expected)
        {
            return None;
        }

        knots.extend(std::iter::repeat_with(|| knot.get()).take(count));
    }
    KnotVector::new(knots).ok()
}

fn references(value: &Value) -> Option<Vec<u64>> {
    value.list()?.iter().map(Value::reference).collect()
}

pub(super) fn curve_carrier_record(id: u64, exchange: &Exchange) -> Option<u64> {
    let record = exchange.records().get(id)?;
    if is_surface_curve_record(record) {
        surface_curve_basis(record)
    } else {
        Some(id)
    }
}

fn numbers(value: &Value) -> Option<Vec<f64>> {
    value.list()?.iter().map(Value::number).collect()
}

pub(super) fn normalize(vector: Vector3) -> Option<UnitVector3> {
    if !vector.is_finite() {
        return None;
    }
    let scale = vector.x.abs().max(vector.y.abs()).max(vector.z.abs());
    if scale == 0.0 {
        return None;
    }
    let scaled = Vector3::new(vector.x / scale, vector.y / scale, vector.z / scale);
    UnitVector3::normalized_by_reciprocal(scaled)
}

fn base_axis_3d(
    axis1: Option<UnitVector3>,
    axis2: Option<UnitVector3>,
    axis3: Option<UnitVector3>,
) -> Option<[UnitVector3; 3]> {
    let z_axis = axis3
        .unwrap_or(UnitVector3::Z_AXIS)
        .recharted_by_reciprocal();
    let default_x = default_reference_axis(z_axis);
    let x_axis = z_axis.perpendicular_direction(*axis1.unwrap_or(default_x).as_raw())?;
    let across = OrthonormalFrame3::from_units(z_axis, x_axis)?.binormal();
    let stated = axis2.unwrap_or(UnitVector3::Y_AXIS);
    let y_axis = match stated.as_raw().dot(*across.as_raw()).partial_cmp(&0.0)? {
        Ordering::Greater => across,
        Ordering::Less => across.negated(),
        Ordering::Equal => return None,
    };
    Some([x_axis, y_axis, z_axis])
}

const AXIS_PARALLEL_TOLERANCE: f64 = EPS_GEOMETRY_READ_EXACT_GEOMETRY;

fn default_reference_axis(axis: UnitVector3) -> UnitVector3 {
    if axis.as_raw().x.abs() >= 1.0 - AXIS_PARALLEL_TOLERANCE {
        UnitVector3::Y_AXIS
    } else {
        UnitVector3::X_AXIS
    }
}

fn transformation_direction<T: Copy>(
    record: &RawRecord,
    name: &str,
    index: usize,
    directions: &BTreeMap<u64, T>,
) -> Result<Option<T>, ()> {
    match transformation_parameter(record, name, index).ok_or(())? {
        Value::Omitted | Value::Derived => Ok(None),
        Value::Reference(id) => directions.get(id).copied().map(Some).ok_or(()),
        _ => Err(()),
    }
}

fn cartesian_transformation_operator(
    record: &RawRecord,
    points: &BTreeMap<u64, FinitePoint3>,
    directions: &BTreeMap<u64, UnitVector3>,
) -> Option<Transform> {
    let axis1 = transformation_direction(
        record,
        "CARTESIAN_TRANSFORMATION_OPERATOR_3D",
        0,
        directions,
    )
    .ok()?;
    let axis2 = transformation_direction(
        record,
        "CARTESIAN_TRANSFORMATION_OPERATOR_3D",
        1,
        directions,
    )
    .ok()?;
    let origin = transformation_parameter(record, "CARTESIAN_TRANSFORMATION_OPERATOR_3D", 2)?
        .reference()
        .and_then(|id| points.get(&id).copied().map(FinitePoint3::get))?;
    let scale = match transformation_parameter(record, "CARTESIAN_TRANSFORMATION_OPERATOR_3D", 3) {
        Some(Value::Omitted | Value::Derived) | None => 1.0,
        Some(value) => value.number()?,
    };
    let scale = PositiveReal::new(scale)?;
    let axis3 = transformation_direction(
        record,
        "CARTESIAN_TRANSFORMATION_OPERATOR_3D",
        4,
        directions,
    )
    .ok()?;
    let [axis_x, axis_y, axis_z] = base_axis_3d(axis1, axis2, axis3)?;
    let axis_x = axis_x.as_raw();
    let axis_y = axis_y.as_raw();
    let axis_z = axis_z.as_raw();
    Transform::affine([
        [
            axis_x.x * scale.get(),
            axis_y.x * scale.get(),
            axis_z.x * scale.get(),
            origin.x,
        ],
        [
            axis_x.y * scale.get(),
            axis_y.y * scale.get(),
            axis_z.y * scale.get(),
            origin.y,
        ],
        [
            axis_x.z * scale.get(),
            axis_y.z * scale.get(),
            axis_z.z * scale.get(),
            origin.z,
        ],
    ])
}

fn cartesian_transformation_operator_2d(
    record: &RawRecord,
    name: &str,
    points: &BTreeMap<u64, Point2>,
    directions: &BTreeMap<u64, HypotDirection2>,
) -> Option<Transform2> {
    let axis1 = transformation_direction(record, name, 0, directions).ok()?;
    let axis2 = transformation_direction(record, name, 1, directions).ok()?;
    let (axis1, axis2) = base_axis_2d(axis1, axis2);
    let origin = transformation_parameter(record, name, 2)?
        .reference()
        .and_then(|id| points.get(&id).copied())?;
    let scale = match transformation_parameter(record, name, 3) {
        Some(Value::Omitted | Value::Derived) | None => 1.0,
        Some(value) => value.number()?,
    };
    let scale = PositiveReal::new(scale)?;
    let [axis1_u, axis1_v] = axis1.get();
    let [axis2_u, axis2_v] = axis2.get();
    Transform2::affine([
        [axis1_u * scale.get(), axis2_u * scale.get(), origin.u],
        [axis1_v * scale.get(), axis2_v * scale.get(), origin.v],
    ])
}

fn base_axis_2d(
    axis1: Option<HypotDirection2>,
    axis2: Option<HypotDirection2>,
) -> (HypotDirection2, HypotDirection2) {
    match (axis1, axis2) {
        (Some(axis1), axis2) => {
            let axis1 = axis1.recharted_by_hypot();
            let mut perpendicular = axis1.quarter_turn();
            if let Some(axis2) = axis2 {
                let [axis2_u, axis2_v] = axis2.recharted_by_hypot().get();
                let [perpendicular_u, perpendicular_v] = perpendicular.get();
                if axis2_u * perpendicular_u + axis2_v * perpendicular_v < 0.0 {
                    perpendicular = axis1.reverse_quarter_turn();
                }
            }
            (axis1, perpendicular)
        }
        (None, Some(axis2)) => {
            let axis2 = axis2.recharted_by_hypot();
            (axis2.reverse_quarter_turn(), axis2)
        }
        (None, None) => (HypotDirection2::X_AXIS, HypotDirection2::Y_AXIS),
    }
}

fn rejection(reason: Option<String>) -> String {
    reason
        .map(|reason| format!(": {reason}"))
        .unwrap_or_default()
}

fn direct_references(record: &RawRecord) -> Vec<u64> {
    record
        .partials
        .iter()
        .flat_map(|partial| &partial.parameters)
        .filter_map(Value::reference)
        .collect()
}

fn optional_direction(
    value: Option<&Value>,
    directions: &BTreeMap<u64, UnitVector3>,
) -> Result<Option<UnitVector3>, ()> {
    match value {
        None | Some(Value::Omitted) => Ok(None),
        Some(Value::Reference(id)) => directions.get(id).copied().map(Some).ok_or(()),
        Some(_) => Err(()),
    }
}

#[cfg(test)]
pub(crate) mod tests;

pub(super) fn reversed_torus_record(record: &RawRecord) -> bool {
    record.partial("DEGENERATE_TOROIDAL_SURFACE").is_none()
        && named_parameter(record, "TOROIDAL_SURFACE", 2)
            .and_then(Value::number)
            .is_some_and(|major| major < 0.0)
}
