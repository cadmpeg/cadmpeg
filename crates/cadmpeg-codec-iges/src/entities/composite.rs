// SPDX-License-Identifier: Apache-2.0
//! Ordered composite-curve projection.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::curve_conversion::TURN_ARCS;
use super::curve_uses::agreed_range;
use super::free_edge::{FreeEdge, FreeSpan};
use super::geometry::{
    entry_transform, points_coincide, WireProjectionInput, WireProjectionOutcome,
};
use crate::directory::{DirectoryEntry, Hierarchy, UseFlag};
use crate::global::{GlobalTable, ProjectedGlobal};
use crate::loss::IgesLossCode;
use crate::parameter::ParameterRecord;
use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::nurbs::bezier::{bezier_blends, bezier_span_count, MAX_BEZIER_BLENDS};
use cadmpeg_ir::geometry::nurbs::homogeneous::{
    HomogeneousSpline, RestrictionError, RANGE_ROUNDING,
};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3, WeightedPole3};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{
    CompositeCurveSegment, CompositeCurveTransition, Curve, CurveGeometry, ProceduralCurve,
    SolvedCurveGeometry,
};
use cadmpeg_ir::ids::{CurveId, EdgeId, VertexId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector};
use cadmpeg_ir::topology::{Point, Sense};
use cadmpeg_ir::unknown::part::Cause;
use cadmpeg_ir::CadIr;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::fmt;

const EPS_COMPOSITE_DEGENERATE: f64 = 1.0e-10;

// resource-cap: MAX_COMPOSITE_CHILDREN = 2
const MAX_COMPOSITE_CHILDREN: usize = 100_000;
// resource-cap: MAX_COMPOSITE_DEGREE = 1
const MAX_COMPOSITE_DEGREE: usize = 1024;
// resource-cap: MAX_COMPOSITE_DEPTH = 4
const MAX_COMPOSITE_DEPTH: usize = 64;
// resource-cap: MAX_COMPOSITE_POLES = 4
const MAX_COMPOSITE_POLES: usize = 1 << 22;

fn composite_minimum_child_count(global_table: GlobalTable) -> usize {
    if matches!(global_table, GlobalTable::V4_0) {
        2
    } else {
        1
    }
}

fn composite_child_type_allowed(entity_type: i64, form: i64, global_table: GlobalTable) -> bool {
    super::base_curve_type_allowed(entity_type, form, global_table)
        || matches!((entity_type, form), (116 | 132, 0))
        || (!matches!(global_table, GlobalTable::V4_0) && matches!((entity_type, form), (106, _)))
}

fn composite_use_flag_valid(use_flag: UseFlag, global_table: GlobalTable) -> bool {
    !matches!(global_table, GlobalTable::V4_0) || use_flag == UseFlag::Geometry
}

fn transform_nurbs_curve(
    nurbs: NurbsCurve,
    transform: cadmpeg_ir::transform::Transform,
) -> Option<NurbsCurve> {
    let (degree, knots, poles, periodic) = nurbs.into_parts();
    let poles = match poles {
        NurbsPoles3::Polynomial { points } => {
            let mut mapped = Vec::with_capacity(points.len());
            for point in points {
                mapped.push(transform.apply_point(point.get())?);
            }
            NurbsPoles3::Polynomial { points: mapped }
        }
        NurbsPoles3::Rational { points } => {
            let mut mapped = Vec::with_capacity(points.len());
            for pole in points {
                mapped.push(WeightedPole3 {
                    point: transform.apply_point(pole.point.get())?,
                    weight: pole.weight,
                });
            }
            NurbsPoles3::Rational { points: mapped }
        }
    };
    NurbsCurve::new(degree, knots, poles, periodic).ok()
}

fn composite_line_font_valid(
    line_font: i64,
    hierarchy: Option<Hierarchy>,
    global_table: GlobalTable,
) -> bool {
    !matches!(global_table, GlobalTable::V4_0)
        || hierarchy == Some(Hierarchy::GlobalDefer)
        || line_font != 0
}

fn composite_logical_connector_use_valid(
    use_flag: UseFlag,
    is_logical_connector: bool,
    global_table: GlobalTable,
) -> bool {
    !is_logical_connector
        || !matches!(global_table, GlobalTable::V5_0 | GlobalTable::V5Later)
        || use_flag == UseFlag::LogicalPositional
}

fn composite_point_member(entry: &DirectoryEntry) -> bool {
    matches!(entry.entity_type, 116 | 132) && entry.form == 0
}

struct CompositePointContext<'map, 'directory, 'parameter, 'decode> {
    entries: &'map crate::directory::SeqIndex<&'directory DirectoryEntry>,
    records: &'map BTreeMap<u32, &'parameter ParameterRecord>,
    global: &'map ProjectedGlobal,
    ctx: &'map DecodeContext<'decode>,
    tolerance: f64,
}

impl CompositePointContext<'_, '_, '_, '_> {
    fn is_point(&self, sequence: u32) -> bool {
        self.entries
            .get(sequence)
            .is_some_and(|entry| composite_point_member(entry))
    }

    fn member_point(&self, sequence: u32) -> Result<Option<Point3>, CodecError> {
        let Some(entry) = self.entries.get(sequence).copied() else {
            return Ok(None);
        };
        if !composite_point_member(entry) {
            return Ok(None);
        }
        let Some(record) = self.records.get(&sequence).copied() else {
            return Ok(None);
        };
        let [Some(x), Some(y), Some(z)] = [record.number(1), record.number(2), record.number(3)]
        else {
            return Ok(None);
        };
        let transform = match entry_transform(
            entry,
            self.entries,
            self.records,
            self.global.matrix_context(),
            self.ctx,
        ) {
            Ok(transform) => transform,
            Err(error) => {
                error.non_resource()?;
                return Ok(None);
            }
        };
        let point = transform.apply_point(Point3::new(
            x * self.global.length_factor_mm(),
            y * self.global.length_factor_mm(),
            z * self.global.length_factor_mm(),
        ));
        Ok(point.map(FinitePoint3::get))
    }
}

fn composite_point_adjacency_valid(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    index: &CompositeIndex,
    child_sequences: &[u32],
    curve_carriers: &BTreeMap<u32, CurveId>,
    context: &CompositePointContext<'_, '_, '_, '_>,
) -> Result<bool, CodecError> {
    let all_points = child_sequences
        .iter()
        .copied()
        .all(|sequence| context.is_point(sequence));
    if child_sequences
        .windows(2)
        .any(|pair| context.is_point(pair[0]) && context.is_point(pair[1]))
        && !(all_points && child_sequences.len() == 2)
    {
        return Ok(false);
    }
    for (position, sequence) in child_sequences.iter().enumerate() {
        if !context.is_point(*sequence) {
            continue;
        }
        let Some(point) = context.member_point(*sequence)? else {
            return Ok(false);
        };
        if let Some(previous) = position
            .checked_sub(1_usize)
            .and_then(|index| child_sequences.get(index))
            .copied()
            .filter(|sequence| !context.is_point(*sequence))
        {
            let Some(curve_id) = curve_carriers.get(&previous) else {
                return Ok(false);
            };
            let Some((_, end)) = curve_endpoints(ctx, ir, curve_id, index, context.tolerance)?
            else {
                return Ok(false);
            };
            if !close_with_tolerance(end.get(), point, Some(context.tolerance)) {
                return Ok(false);
            }
        }
        if let Some(next) = position
            .checked_add(1_usize)
            .and_then(|index| child_sequences.get(index))
            .copied()
            .filter(|sequence| !context.is_point(*sequence))
        {
            let Some(curve_id) = curve_carriers.get(&next) else {
                return Ok(false);
            };
            let Some((start, _)) = curve_endpoints(ctx, ir, curve_id, index, context.tolerance)?
            else {
                return Ok(false);
            };
            if !close_with_tolerance(point, start.get(), Some(context.tolerance)) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Type142CurveSpace {
    Parameter,
    Model,
}

pub(super) fn curve_carrier_id(
    sequence: u32,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    space: Type142CurveSpace,
) -> Option<CurveId> {
    curve_carrier_sequence(sequence, entries, records, space)
        .map(|carrier| crate::ids::curve(&crate::ids::Stem::directory(carrier)))
}

pub(super) fn curve_carrier_sequence(
    sequence: u32,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    space: Type142CurveSpace,
) -> Option<u32> {
    let entry = entries.get(sequence).copied()?;
    let carrier_sequence = if entry.entity_type == 142 && entry.form == 0 {
        let index = match space {
            Type142CurveSpace::Parameter => crate::parameter::pointers::CURVE_ON_SURFACE_PCURVE,
            Type142CurveSpace::Model => crate::parameter::pointers::CURVE_ON_SURFACE_CURVE,
        };
        // Type 142 is a relationship entity: model callers take the 3D C
        // pointer and parameter callers take the UV B pointer.
        super::pointer(records.get(&sequence)?, index)?
    } else {
        sequence
    };
    Some(carrier_sequence)
}

#[derive(Clone)]
struct CompositeEdge {
    start: VertexId,
    end: VertexId,
    param_range: Option<FiniteVector<2>>,
}

#[derive(Default)]
pub(super) struct CompositeIndex {
    curve_positions: HashMap<CurveId, usize>,
    edges: HashMap<CurveId, Vec<CompositeEdge>>,
    vertex_points: HashMap<VertexId, FinitePoint3>,
}

impl CompositeIndex {
    pub(super) fn from_ir(ir: &CadIr) -> Self {
        let mut curve_positions = HashMap::with_capacity(ir.geometry.curves.len());
        for (position, curve) in ir.geometry.curves.iter().enumerate() {
            curve_positions.entry(curve.id.clone()).or_insert(position);
        }
        let mut edges = HashMap::<CurveId, Vec<CompositeEdge>>::new();
        for edge in &ir.geometry.edges {
            if let (Some(curve), Some(ends)) = (edge.curve(), &edge.ends) {
                edges.entry(curve.clone()).or_default().push(CompositeEdge {
                    start: ends.start.clone(),
                    end: ends.end.clone(),
                    param_range: edge.param_range(),
                });
            }
        }
        let records = TopologyRecords::new(&ir.geometry);
        let mut vertex_points =
            HashMap::<VertexId, FinitePoint3>::with_capacity(ir.geometry.vertices.len());
        for vertex in &ir.geometry.vertices {
            if let Some(point) = records.points(vertex.point.as_str()) {
                (vertex_points.entry(vertex.id.clone())).or_insert(point.position());
            }
        }
        Self {
            curve_positions,
            edges,
            vertex_points,
        }
    }

    pub(super) fn curve_by_id<'a>(&self, ir: &'a CadIr, curve_id: &CurveId) -> Option<&'a Curve> {
        self.curve_positions
            .get(curve_id)
            .and_then(|position| ir.geometry.curves.get(*position))
    }

    pub(super) fn add_edge(
        &mut self,
        curve: &CurveId,
        curve_index: usize,
        ends: [(&VertexId, FinitePoint3); 2],
        param_range: Option<FiniteVector<2>>,
    ) {
        self.curve_positions.insert(curve.clone(), curve_index);
        let [start, end] = ends.map(|(vertex, _)| vertex.clone());
        self.edges
            .entry(curve.clone())
            .or_default()
            .push(CompositeEdge {
                start,
                end,
                param_range,
            });
        for (vertex, point) in ends {
            self.vertex_points.insert(vertex.clone(), point);
        }
    }
}

fn point_for_vertex(
    ir: &CadIr,
    id: &VertexId,
    index: Option<&CompositeIndex>,
) -> Option<FinitePoint3> {
    if let Some(index) = index {
        return index.vertex_points.get(id).copied();
    }
    let point = &ir
        .geometry
        .vertices
        .iter()
        .find(|vertex| vertex.id == *id)?
        .point;
    ir.geometry
        .points
        .iter()
        .find(|candidate| candidate.id == *point)
        .map(Point::position)
}

fn select_composite_edge<'edges>(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    index: Option<&CompositeIndex>,
    geometry: &SolvedCurveGeometry,
    candidates: &'edges [CompositeEdge],
    tolerance: f64,
) -> Result<Option<(FiniteVector<2>, &'edges CompositeEdge)>, ResourceLimit> {
    let on_line = matches!(geometry, SolvedCurveGeometry::Line(_));
    let edges = candidates.iter().filter_map(|edge| {
        let points = if on_line {
            Some([
                point_for_vertex(ir, &edge.start, index)?.get(),
                point_for_vertex(ir, &edge.end, index)?.get(),
            ])
        } else {
            None
        };
        Some((edge.param_range?, points, edge))
    });
    Ok(agreed_range(ctx, geometry, edges, tolerance)?.stated())
}

impl CompositeIndex {
    pub(super) fn vertex_checked_range(
        &self,
        ctx: &DecodeContext<'_>,
        curve_id: &CurveId,
        geometry: &SolvedCurveGeometry,
        tolerance: f64,
    ) -> Result<Option<FiniteVector<2>>, ResourceLimit> {
        let edges = || {
            self.edges
                .get(curve_id)
                .into_iter()
                .flatten()
                .filter_map(|edge| {
                    let point = |vertex| self.vertex_points.get(vertex).map(|point| point.get());
                    let points = [point(&edge.start)?, point(&edge.end)?];
                    Some((edge.param_range?, Some(points), ()))
                })
        };
        let agreed = agreed_range(ctx, geometry, edges(), tolerance)?;
        if matches!(agreed, super::curve_uses::AgreedRange::Unstated)
            && !matches!(geometry, SolvedCurveGeometry::Line(_))
        {
            return Ok(agreed_range(
                ctx,
                geometry,
                edges().map(|(range, _, value)| (range, None, value)),
                tolerance,
            )?
            .stated()
            .map(|(range, ())| range));
        }
        Ok(agreed.stated().map(|(range, ())| range))
    }
}

#[derive(Debug)]
struct ConcatenatedNurbs<T> {
    nurbs: NurbsCurve,
    segments: ConcatenatedSegments<T>,
}

#[derive(Debug)]
struct ConcatenatedSegment<T> {
    child_start: f64,
    end: f64,
    child: T,
}

#[derive(Debug)]
struct ConcatenatedSegments<T> {
    preceding: Vec<ConcatenatedSegment<T>>,
    last: ConcatenatedSegment<T>,
}

impl<T> ConcatenatedSegments<T> {
    fn end(&self) -> f64 {
        self.last.end
    }

    fn into_iter(self) -> impl Iterator<Item = ConcatenatedSegment<T>> {
        self.preceding.into_iter().chain(std::iter::once(self.last))
    }
}

/// The curve run backwards over its active domain, and the image of `interval`.
pub(super) fn reverse_nurbs(
    mut curve: NurbsCurve,
    interval: [f64; 2],
) -> Result<(NurbsCurve, [f64; 2]), CompositeCurveError> {
    let Ok(degree) = usize::try_from(curve.degree()) else {
        return Err(CompositeCurveError::ReversedChildDegree {
            degree: curve.degree(),
        });
    };
    let control_count = curve.pole_count();
    let [start, end] = interval;
    let (Some(finite_start), Some(finite_end)) = (FiniteReal::new(start), FiniteReal::new(end))
    else {
        return Err(CompositeCurveError::ReversedChildInterval { start, end });
    };
    if start > end {
        return Err(CompositeCurveError::ReversedChildInterval { start, end });
    }
    let (domain_start, domain_end) = (curve.knots()[degree], curve.knots()[control_count]);
    let non_finite = || CompositeCurveError::ReversedChildReflectionNonFinite {
        domain_start,
        domain_end,
    };
    let (Some(lower), Some(upper)) = (FiniteReal::new(domain_start), FiniteReal::new(domain_end))
    else {
        return Err(non_finite());
    };
    if domain_start >= domain_end {
        return Err(non_finite());
    }
    if start < domain_start || end > domain_end {
        return Err(CompositeCurveError::ReversedChildIntervalOutsideDomain {
            start,
            end,
            domain_start,
            domain_end,
        });
    }
    let reflect = |parameter| {
        cadmpeg_ir::scalar::reflect_parameter(parameter, lower, upper)
            .map(FiniteReal::get)
            .ok_or_else(non_finite)
    };
    let reversed_range = [reflect(finite_end)?, reflect(finite_start)?];
    curve
        .reverse_parameterization_in_range(lower, upper)
        .ok_or_else(non_finite)?;
    Ok((curve, reversed_range))
}

fn trim_nurbs_to_interval(
    curve: &NurbsCurve,
    interval: [f64; 2],
) -> Result<Option<NurbsCurve>, CompositeCurveError> {
    match curve.restricted(interval, RANGE_ROUNDING) {
        Ok(trimmed) => Ok(Some(trimmed)),
        Err(RestrictionError::Carrier(error)) => Err(error.into()),
        Err(_) => Ok(None),
    }
}

#[derive(Debug, thiserror::Error)]
pub(super) enum DegreeElevationError {
    #[error("the composite degree {degree} is above the supported bound {bound}")]
    TargetDegree { degree: u32, bound: usize },
    /// The child's poles and weights do not state a usable homogeneous net.
    #[error("the child states no usable homogeneous control net")]
    HomogeneousControlNet,
}

#[derive(Debug, thiserror::Error)]
pub(super) enum CompositeCurveError {
    #[error(transparent)]
    Carrier(#[from] cadmpeg_ir::geometry::nurbs::NurbsError),
    #[error("{0}")]
    Elevation(#[from] DegreeElevationError),
    #[error("the composite states no child curve")]
    EmptyChildList,
    #[error(
        "child {child} states the interval [{start}, {end}], and its knot vector [{first}, {last}] does not span its declared interval"
    )]
    ChildKnots {
        child: usize,
        start: f64,
        end: f64,
        first: f64,
        last: f64,
    },
    #[error("the composite nests deeper than {limit} levels")]
    NestingLimit { limit: usize },
    #[error("the composite holds more than {limit} child poles")]
    PoleLimit { limit: usize },
    #[error("the boundary composes more than {limit} parameter curves")]
    PcurvePieceLimit { limit: usize },
    /// Raising the children's Bézier spans to the composite degree exceeds
    /// [`MAX_BEZIER_BLENDS`].
    #[error("raising the children to the composite degree {degree} exceeds MAX_BEZIER_BLENDS")]
    ElevationBlendLimit { degree: u32 },
    #[error(transparent)]
    Resource(#[from] cadmpeg_core::CodecError),
    #[error("a reversed child states the degree {degree}, which is not a usize")]
    ReversedChildDegree { degree: u32 },
    /// A reversed child's stated interval is non-finite or decreasing.
    #[error("a reversed child states the interval [{start}, {end}]")]
    ReversedChildInterval { start: f64, end: f64 },
    #[error(
        "a reversed child states the interval [{start}, {end}], which is outside its domain [{domain_start}, {domain_end}]"
    )]
    ReversedChildIntervalOutsideDomain {
        start: f64,
        end: f64,
        domain_start: f64,
        domain_end: f64,
    },
    #[error("reflecting a child about its domain [{domain_start}, {domain_end}] is not finite")]
    ReversedChildReflectionNonFinite { domain_start: f64, domain_end: f64 },
    #[error("child {child} states the reversed interval [{start}, {end}]")]
    ChildIntervalReversed { child: usize, start: f64, end: f64 },
    #[error("a child states the non-positive or non-finite weight {weight}")]
    ChildWeight { weight: f64 },
    #[error("a child states the non-finite end parameter {end}")]
    ChildEndParameter { end: f64 },
    #[error("two children join on the non-positive or non-finite weight scale {scale}")]
    JoinWeightScale { scale: f64 },
    #[error("the joined carrier states no point at the endpoint parameter {t}")]
    EndpointEvaluation { t: f64 },
}

impl From<cadmpeg_core::decode::ResourceLimit> for CompositeCurveError {
    fn from(limit: cadmpeg_core::decode::ResourceLimit) -> Self {
        Self::Resource(limit.into())
    }
}

impl CompositeCurveError {
    pub(super) fn non_resource(self) -> Result<Self, CodecError> {
        match self {
            Self::Resource(error) => Err(error),
            error => Ok(error),
        }
    }
}

struct ComposedChild<T> {
    spline: HomogeneousSpline,
    ends: [Option<FinitePoint3>; 2],
    start: f64,
    child: T,
}

fn composed_child<T>(
    position: usize,
    (curve, [start, end], child): (NurbsCurve, [f64; 2], T),
    degree: u32,
) -> Result<ComposedChild<T>, CompositeCurveError> {
    if start >= end {
        return Err(CompositeCurveError::ChildIntervalReversed {
            child: position,
            start,
            end,
        });
    }
    let mut spline = HomogeneousSpline::from(&curve);
    let [first, last] =
        [spline.knots().first(), spline.knots().last()].map(|knot| knot.map_or(f64::NAN, |k| *k));
    if spline.domain() != [start, end] || [first, last] != [start, end] {
        return Err(CompositeCurveError::ChildKnots {
            child: position,
            start,
            end,
            first,
            last,
        });
    }
    let poles = curve.pole_rows();
    let count = curve.pole_count();
    if let Some(weight) = (0..count)
        .filter_map(|index| poles.weight_at(index))
        .find(|weight| *weight <= 0.0)
    {
        return Err(CompositeCurveError::ChildWeight { weight });
    }
    let ends = [Some(0_usize), count.checked_sub(1_usize)]
        .map(|index| index.and_then(|index| poles.point_at(index)));
    if spline.degree() < degree {
        if usize::try_from(degree).map_or(true, |degree| degree > MAX_COMPOSITE_DEGREE) {
            return Err(DegreeElevationError::TargetDegree {
                degree,
                bound: MAX_COMPOSITE_DEGREE,
            }
            .into());
        }
        spline = spline
            .elevated(degree)
            .ok_or(DegreeElevationError::HomogeneousControlNet)?;
    }
    Ok(ComposedChild {
        spline,
        ends,
        start,
        child,
    })
}

fn concatenate_nurbs<T>(
    ctx: &DecodeContext<'_>,
    children: Vec<(NurbsCurve, [f64; 2], T)>,
    join_tolerance: Option<f64>,
) -> Result<Option<ConcatenatedNurbs<T>>, CompositeCurveError> {
    let Some(degree) = children.iter().map(|(curve, _, _)| curve.degree()).max() else {
        return Err(CompositeCurveError::EmptyChildList);
    };
    if let Some(elevated_degree) = usize::try_from(degree)
        .ok()
        .filter(|degree| *degree <= MAX_COMPOSITE_DEGREE)
    {
        let mut blends = Some(0_usize);
        for (curve, interval, _) in &children {
            if curve.degree() < degree {
                blends = blends.and_then(|total| {
                    bezier_blends(bezier_span_count(curve.knots(), *interval), elevated_degree)
                        .and_then(|child| total.checked_add(child))
                });
            }
        }
        if blends.is_none_or(|blends| blends > MAX_BEZIER_BLENDS) {
            return Err(CompositeCurveError::ElevationBlendLimit { degree });
        }
    }
    let mut children = children
        .into_iter()
        .enumerate()
        .map(|(position, child)| composed_child(position, child, degree))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter();
    let Some(first) = children.next() else {
        return Err(CompositeCurveError::EmptyChildList);
    };
    let finite_end = |spline: &HomogeneousSpline| {
        let [_, end] = spline.domain();
        if end.is_finite() {
            Ok(end)
        } else {
            Err(CompositeCurveError::ChildEndParameter { end })
        }
    };
    let mut joined = first.spline.starting_at(0.0);
    let [_, mut last_point] = first.ends;
    let mut segments = ConcatenatedSegments {
        preceding: Vec::new(),
        last: ConcatenatedSegment {
            child_start: first.start,
            end: finite_end(&joined)?,
            child: first.child,
        },
    };
    for next in children {
        let [first_point, end_point] = next.ends;
        let meets = last_point.zip(first_point).is_some_and(|(last, first)| {
            close_with_tolerance(last.get(), first.get(), join_tolerance)
        });
        if !meets {
            return Ok(None);
        }
        last_point = end_point;
        let [previous, following] = [joined.poles().last(), next.spline.poles().first()]
            .map(|pole| pole.map_or(f64::NAN, |pole| pole[3]));
        joined
            .append(next.spline)
            .ok_or(CompositeCurveError::JoinWeightScale {
                scale: previous / following,
            })?;
        let segment = ConcatenatedSegment {
            child_start: next.start,
            end: finite_end(&joined)?,
            child: next.child,
        };
        let preceding = std::mem::replace(&mut segments.last, segment);
        segments.preceding.push(preceding);
    }
    let nurbs = joined.without_equal_weights().into_curve()?;
    let endpoint = |t: f64| -> Result<FinitePoint3, CompositeCurveError> {
        finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, &nurbs, t),
        )?)
        .map_err(CodecError::from)?
        .ok_or(CompositeCurveError::EndpointEvaluation { t })
    };
    endpoint(0.0)?;
    endpoint(segments.end())?;
    Ok(Some(ConcatenatedNurbs { nurbs, segments }))
}

fn bounded_edge_for_curve(
    ir: &CadIr,
    curve_id: &CurveId,
    tolerance: f64,
    index: Option<&CompositeIndex>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(FiniteVector<2>, CompositeEdge)>, ResourceLimit> {
    let curve = match index {
        Some(index) => index
            .curve_positions
            .get(curve_id)
            .and_then(|position| ir.geometry.curves.get(*position)),
        None => ir
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id == *curve_id),
    };
    let Some(curve) = curve else {
        return Ok(None);
    };
    let edge_candidates: Cow<'_, [CompositeEdge]> = match index {
        Some(index) => Cow::Borrowed(index.edges.get(curve_id).map_or(&[][..], Vec::as_slice)),
        None => {
            let edges = ir
                .geometry
                .edges
                .iter()
                .filter(|edge| edge.curve() == Some(curve_id));
            let mut candidates = Vec::new();
            for edge in edges {
                let Some(ends) = &edge.ends else {
                    continue;
                };
                candidates.push(CompositeEdge {
                    start: ends.start.clone(),
                    end: ends.end.clone(),
                    param_range: edge.param_range(),
                });
            }
            Cow::Owned(candidates)
        }
    };
    let Some(geometry) = curve.geometry.solved() else {
        return Ok(None);
    };
    Ok(
        select_composite_edge(ctx, ir, index, geometry, &edge_candidates, tolerance)?
            .map(|(range, edge)| (range, edge.clone())),
    )
}

type FlattenedComposites = HashMap<CurveId, (usize, (NurbsCurve, [f64; 2]))>;

fn add_child_poles(poles: &mut usize, child: &NurbsCurve) -> Result<(), CompositeCurveError> {
    *poles = poles
        .checked_add(child.pole_count())
        .filter(|poles| *poles <= MAX_COMPOSITE_POLES)
        .ok_or(CompositeCurveError::PoleLimit {
            limit: MAX_COMPOSITE_POLES,
        })?;
    Ok(())
}

fn bounded_nurbs_for_id(
    ir: &CadIr,
    curve_id: &CurveId,
    depth: usize,
    join_tolerance: Option<f64>,
    ctx: &DecodeContext<'_>,
    index: Option<&CompositeIndex>,
    flattened: &mut FlattenedComposites,
) -> Result<Option<(NurbsCurve, [f64; 2])>, CompositeCurveError> {
    let _nested = ctx.enter_nested("iges_composite_flatten")?;
    if depth >= MAX_COMPOSITE_DEPTH {
        return Err(CompositeCurveError::NestingLimit {
            limit: MAX_COMPOSITE_DEPTH,
        });
    }
    let curve = match index {
        Some(index) => index
            .curve_positions
            .get(curve_id)
            .and_then(|position| ir.geometry.curves.get(*position)),
        None => ir
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id == *curve_id),
    };
    let Some(curve) = curve else {
        return Ok(None);
    };
    if let Some(SolvedCurveGeometry::Composite { segments, .. }) = curve.geometry.solved() {
        if let Some((_, (nurbs, range))) = flattened
            .get(curve_id)
            .filter(|(flattened_at, _)| depth <= *flattened_at)
        {
            return Ok(Some((nurbs.clone(), *range)));
        }
        let mut children = Vec::new();
        let mut poles = 0;
        for segment in segments {
            let Some(next_depth) = depth.checked_add(1_usize) else {
                return Err(CompositeCurveError::NestingLimit {
                    limit: MAX_COMPOSITE_DEPTH,
                });
            };
            let Some(child) = bounded_nurbs_for_id(
                ir,
                &segment.curve,
                next_depth,
                join_tolerance,
                ctx,
                index,
                flattened,
            )?
            else {
                return Ok(None);
            };
            add_child_poles(&mut poles, &child.0)?;
            let (curve, range) = if segment.same_sense {
                child
            } else {
                reverse_nurbs(child.0, child.1)?
            };
            children.push((curve, range, ()));
        }
        let Some(concatenated) = concatenate_nurbs(ctx, children, join_tolerance)? else {
            return Ok(None);
        };
        let range = [0.0, concatenated.segments.end()];
        if depth > 0 {
            flattened.insert(
                curve_id.clone(),
                (depth, (concatenated.nurbs.clone(), range)),
            );
        }
        return Ok(Some((concatenated.nurbs, range)));
    }
    let Some((interval, edge)) =
        bounded_edge_for_curve(ir, curve_id, join_tolerance.unwrap_or(0.0), index, ctx)?
    else {
        return Ok(None);
    };
    let interval = interval.get();
    let Some(solved) = curve.geometry.solved() else {
        return Ok(None);
    };
    Ok(match solved {
        SolvedCurveGeometry::Nurbs(nurbs) => {
            trim_nurbs_to_interval(nurbs, interval)?.map(|trimmed| (trimmed, interval))
        }
        SolvedCurveGeometry::Line(_) => {
            let (Some(start), Some(end)) = (
                point_for_vertex(ir, &edge.start, index),
                point_for_vertex(ir, &edge.end, index),
            ) else {
                return Ok(None);
            };
            let knots = vec![0.0, 0.0, 1.0, 1.0];
            let points = vec![start, end];
            Some((
                NurbsCurve::new(1, knots, NurbsPoles3::Polynomial { points }, false)?,
                [0.0, 1.0],
            ))
        }
        SolvedCurveGeometry::Circle(_)
        | SolvedCurveGeometry::Ellipse(_)
        | SolvedCurveGeometry::Parabola(_) => {
            let Ok(nurbs) = solved.to_nurbs(interval, TURN_ARCS) else {
                return Ok(None);
            };
            anchor_analytic_nurbs_endpoint_poles(
                ctx,
                nurbs,
                interval,
                ir,
                index,
                &edge,
                join_tolerance,
            )?
            .map(|nurbs| (nurbs, interval))
        }
        _ => None,
    })
}

pub(super) fn bounded_parameter_range_for_curve(
    ir: &CadIr,
    curve_id: &CurveId,
    tolerance: f64,
    index: Option<&CompositeIndex>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<[f64; 2]>, CodecError> {
    Ok(bounded_edge_for_curve(ir, curve_id, tolerance, index, ctx)?.map(|(range, _)| range.get()))
}

pub(super) fn bounded_nurbs_for_curve(
    ir: &CadIr,
    curve_id: &CurveId,
    tolerance: Option<f64>,
    ctx: &DecodeContext<'_>,
    index: Option<&CompositeIndex>,
) -> Result<Option<(NurbsCurve, [f64; 2])>, CompositeCurveError> {
    bounded_nurbs_for_id(
        ir,
        curve_id,
        0,
        tolerance.filter(|tolerance| tolerance.is_finite() && *tolerance >= 0.0),
        ctx,
        index,
        &mut HashMap::new(),
    )
}

fn close(left: Point3, right: Point3) -> bool {
    if !left.is_finite() || !right.is_finite() {
        return false;
    }
    let scale = left
        .x
        .abs()
        .max(left.y.abs())
        .max(left.z.abs())
        .max(right.x.abs())
        .max(right.y.abs())
        .max(right.z.abs())
        .max(1.0);
    (left.x - right.x).abs() <= scale * EPS_COMPOSITE_DEGENERATE
        && (left.y - right.y).abs() <= scale * EPS_COMPOSITE_DEGENERATE
        && (left.z - right.z).abs() <= scale * EPS_COMPOSITE_DEGENERATE
}

pub(super) fn close_with_tolerance(left: Point3, right: Point3, tolerance: Option<f64>) -> bool {
    match tolerance {
        Some(tolerance) if tolerance.is_finite() && tolerance >= 0.0 => {
            points_coincide(left, right, tolerance)
        }
        _ => close(left, right),
    }
}

fn curve_endpoints(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &CadIr,
    curve_id: &CurveId,
    index: &CompositeIndex,
    tolerance: f64,
) -> Result<Option<(FinitePoint3, FinitePoint3)>, CodecError> {
    let Some(curve_position) = index.curve_positions.get(curve_id) else {
        return Ok(None);
    };
    let Some(curve) = ir.geometry.curves.get(*curve_position) else {
        return Ok(None);
    };
    let Some(candidates) = index.edges.get(curve_id) else {
        return Ok(None);
    };
    let Some(geometry) = curve.geometry.solved() else {
        return Ok(None);
    };
    let edge = select_composite_edge(ctx, ir, Some(index), geometry, candidates, tolerance)?;
    Ok(edge.and_then(|(_, edge)| {
        Some((
            point_for_vertex(ir, &edge.start, Some(index))?,
            point_for_vertex(ir, &edge.end, Some(index))?,
        ))
    }))
}

fn anchor_analytic_nurbs_endpoint_poles(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    nurbs: NurbsCurve,
    interval: [f64; 2],
    ir: &CadIr,
    index: Option<&CompositeIndex>,
    edge: &CompositeEdge,
    tolerance: Option<f64>,
) -> Result<Option<NurbsCurve>, CodecError> {
    let Some(tolerance) = tolerance else {
        return Ok(Some(nurbs));
    };
    let (Some(start), Some(end)) = (
        point_for_vertex(ir, &edge.start, index),
        point_for_vertex(ir, &edge.end, index),
    ) else {
        return Ok(None);
    };
    let Some(evaluated_start) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
        cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, &nurbs, interval[0]),
    )?)?
    else {
        return Ok(None);
    };
    let Some(evaluated_end) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
        cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, &nurbs, interval[1]),
    )?)?
    else {
        return Ok(None);
    };
    if !close_with_tolerance(evaluated_start.get(), start.get(), Some(tolerance))
        || !close_with_tolerance(evaluated_end.get(), end.get(), Some(tolerance))
    {
        return Ok(None);
    }
    let Some(last) = nurbs.pole_count().checked_sub(1) else {
        return Ok(None);
    };
    let mut nurbs = nurbs;
    Ok(nurbs
        .try_map_control_points(|index, point| {
            let mapped = if index == last {
                end
            } else if index == 0 {
                start
            } else {
                point
            };
            Ok::<_, ()>(mapped)
        })
        .ok()
        .map(|()| nurbs))
}

type ChildEnds = (FinitePoint3, FinitePoint3);

/// The senses in which the children of a composite join end to start within
/// `tolerance`, where the stated senses do not join them. Of two such choices,
/// the one with fewer reversed children holds, and then the one that keeps the
/// first child. A child whose two ends coincide has no sense, so it gives none.
pub(super) fn joining_senses(endpoints: &[ChildEnds], tolerance: f64) -> Option<Vec<Sense>> {
    let meet = |left: FinitePoint3, right: FinitePoint3| {
        close_with_tolerance(left.get(), right.get(), Some(tolerance))
    };
    let (&(first_start, first_end), rest) = endpoints.split_first()?;
    if rest.is_empty() || endpoints.iter().any(|&(start, end)| meet(start, end)) {
        return None;
    }
    let chain = |first: Sense| {
        let mut senses = vec![first];
        let mut reached = match first {
            Sense::Forward => first_end,
            Sense::Reversed => first_start,
        };
        for &(start, end) in rest {
            let (sense, next) = match (meet(reached, start), meet(reached, end)) {
                (true, false) => (Sense::Forward, end),
                (false, true) => (Sense::Reversed, start),
                _ => return None,
            };
            senses.push(sense);
            reached = next;
        }
        Some(senses)
    };
    let reversed = |senses: &Vec<Sense>| {
        senses
            .iter()
            .filter(|sense| **sense == Sense::Reversed)
            .count()
    };
    [Sense::Forward, Sense::Reversed]
        .into_iter()
        .filter_map(chain)
        .min_by_key(reversed)
}

fn native_child_ends(
    ir: &CadIr,
    index: &CompositeIndex,
    child_curves: &[CurveId],
    join_tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<ChildEnds>>, CodecError> {
    let mut endpoints = Vec::new();
    for curve_id in child_curves {
        let Some(endpoint) = curve_endpoints(ctx, ir, curve_id, index, join_tolerance)? else {
            return Ok(None);
        };
        endpoints.push(endpoint);
    }
    Ok(Some(endpoints))
}

fn project_native_composite(
    ir: &mut CadIr,
    index: &mut CompositeIndex,
    carrier: CompositeCarrier<'_>,
    children: impl IntoIterator<Item = (ChildEnds, Sense)>,
    ctx: &DecodeContext<'_>,
    sequences: &mut super::geometry::SourceSequences,
) -> Result<Result<EdgeId, String>, CodecError> {
    let CompositeCarrier {
        entry,
        child_curves,
        join_tolerance,
        ..
    } = carrier;
    let (endpoints, senses): (Vec<_>, Vec<_>) = children
        .into_iter()
        .map(|((start, end), sense)| match sense {
            Sense::Forward => ((start, end), sense),
            Sense::Reversed => ((end, start), sense),
        })
        .unzip();
    let (Some(start), Some(end)) = (
        endpoints.first().map(|pair| pair.0),
        endpoints.last().map(|pair| pair.1),
    ) else {
        return Ok(Err("composite has no child endpoints".into()));
    };
    let (start, end) = match carrier.transform {
        Some(transform) => {
            let (Some(start), Some(end)) = (
                transform.apply_point(start.get()),
                transform.apply_point(end.get()),
            ) else {
                return Ok(Err(
                    "composite placement produces non-finite endpoints".into()
                ));
            };
            (start, end)
        }
        None => (start, end),
    };
    let mut segments = Vec::new();
    for (position, (curve, sense)) in child_curves.iter().zip(senses).enumerate() {
        let next_index = match position.checked_add(1_usize) {
            Some(next) if next < endpoints.len() => next,
            _ => 0,
        };
        let transition = if endpoints
            .get(position)
            .zip(endpoints.get(next_index))
            .is_some_and(|(current, next)| {
                close_with_tolerance(current.1.get(), next.0.get(), Some(join_tolerance))
            }) {
            CompositeCurveTransition::Continuous
        } else {
            CompositeCurveTransition::Discontinuous
        };
        segments.push(CompositeCurveSegment {
            curve: curve.clone(),
            same_sense: sense == Sense::Forward,
            transition,
        });
    }
    let segments = match cadmpeg_ir::geometry::CompositeCurveSegments::try_from(segments) {
        Ok(segments) => segments,
        Err(error) => return Ok(Err(format!("composite segments are invalid: {error}"))),
    };
    let base = SolvedCurveGeometry::Composite {
        segments,
        self_intersect: None,
    };
    let geometry = match carrier.transform {
        Some(transform) => {
            let placed = match cadmpeg_ir::geometry::PlacedCurve::try_new(Box::new(base), transform)
            {
                Ok(placed) => placed,
                Err(error) => return Ok(Err(format!("composite placement is invalid: {error}"))),
            };
            SolvedCurveGeometry::Transformed(placed)
        }
        None => base,
    };
    let closed = super::geometry::points_coincide(start.get(), end.get(), join_tolerance);
    let staged = FreeEdge::stage(
        ctx,
        "iges_geometry_composites",
        entry,
        CurveGeometry::Solved(geometry),
        FreeSpan {
            start,
            end: (!closed).then_some(end),
            parameter_range: None,
            tolerance: None,
        },
    )?;
    index.add_edge(
        &staged.curve.id,
        ir.geometry.curves.len(),
        staged.ends(),
        staged.param_range(),
    );
    Ok(Ok(staged.push(ir, sequences)))
}

#[derive(Clone, Copy)]
struct CompositeCarrier<'a> {
    entry: &'a DirectoryEntry,
    child_curves: &'a [CurveId],
    join_tolerance: f64,
    missing_child: Option<u32>,
    transform: Option<cadmpeg_ir::transform::Transform>,
}

enum CompositeRefusal {
    NoChildCarrier,
    Child(CompositeCurveError),
    JoinedCarrier(CompositeCurveError),
    Elevation(CompositeCurveError),
    Other(CompositeCurveError),
}

impl fmt::Display for CompositeRefusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoChildCarrier => {
                formatter.write_str("a child has no bounded line or NURBS carrier")
            }
            Self::Child(error) => write!(formatter, "a child states no curve carrier: {error}"),
            Self::JoinedCarrier(error) => write!(
                formatter,
                "the joined children state no curve carrier: {error}"
            ),
            Self::Elevation(error) => write!(
                formatter,
                "a child does not raise to the composite degree: {error}"
            ),
            Self::Other(error) => error.fmt(formatter),
        }
    }
}

fn project_degraded_composite(
    ir: &mut CadIr,
    index: &mut CompositeIndex,
    carrier: CompositeCarrier<'_>,
    reason: impl fmt::Display,
    ctx: &DecodeContext<'_>,
    sequences: &mut super::geometry::SourceSequences,
    losses: &mut Vec<LossNote>,
) -> Result<Option<EdgeId>, CodecError> {
    let edge = project_ordered_composite(ir, index, carrier, &reason, ctx, sequences, losses)?;
    if edge.is_some() {
        charge_degraded_composite(losses, carrier.entry, reason);
    }
    Ok(edge)
}

const UNJOINED: &str = "child endpoints do not join within the Global minimum resolution";

/// Charges a composite whose children do not join as the source states them.
pub(super) fn charge_unjoined_composite(losses: &mut Vec<LossNote>, entry: &DirectoryEntry) {
    charge_degraded_composite(losses, entry, UNJOINED);
}

fn charge_degraded_composite(
    losses: &mut Vec<LossNote>,
    entry: &DirectoryEntry,
    reason: impl fmt::Display,
) {
    super::push_attributed_loss(
        losses,
        entry,
        IgesLossCode::CompositeCarrierDegraded,
        format_args!(
            "IGES Type 102 entity D{} has no admitted concatenated carrier because {reason}; \
             the ordered native composite carrier was retained",
            entry.sequence
        ),
    );
}

/// The composite of the children in their stated order and senses. Where none
/// can be constructed, the entity is given up for `reason`.
fn project_ordered_composite(
    ir: &mut CadIr,
    index: &mut CompositeIndex,
    carrier: CompositeCarrier<'_>,
    reason: impl fmt::Display,
    ctx: &DecodeContext<'_>,
    sequences: &mut super::geometry::SourceSequences,
    losses: &mut Vec<LossNote>,
) -> Result<Option<EdgeId>, CodecError> {
    let edge =
        match native_child_ends(ir, index, carrier.child_curves, carrier.join_tolerance, ctx)? {
            Some(ends) => match project_native_composite(
                ir,
                index,
                carrier,
                ends.into_iter().map(|ends| (ends, Sense::Forward)),
                ctx,
                sequences,
            )? {
                Ok(edge) => Some(edge),
                Err(detail) => {
                    super::push_geometry_loss_needing(
                        losses,
                        carrier.entry,
                        carrier.missing_child,
                        Cause::Undecoded,
                        format_args!(
                            "{reason}, and no ordered native composite carrier can be constructed: \
                             {detail}"
                        ),
                    );
                    return Ok(None);
                }
            },
            None => None,
        };
    if edge.is_none() {
        super::push_geometry_loss_needing(
            losses,
            carrier.entry,
            carrier.missing_child,
            Cause::Undecoded,
            format_args!("{reason}, and no ordered native composite carrier can be constructed"),
        );
    }
    Ok(edge)
}

/// Charges a composite whose children join end to start only when `reversed`
/// of `total` constituents run backward.
pub(super) fn charge_reversed_child_composite(
    losses: &mut Vec<LossNote>,
    entry: &DirectoryEntry,
    reversed: usize,
    total: usize,
) {
    super::push_attributed_loss(
        losses,
        entry,
        IgesLossCode::CompositeChildSenseAssumed,
        format_args!(
            "the children of IGES Type 102 entity D{} join end to start only when {reversed} \
             of {total} run backward, and are read so",
            entry.sequence,
        ),
    );
}

/// The composite whose children join when the senses of [`joining_senses`]
/// replace the stated ones, `None` where no such senses exist.
fn project_reversed_child_composite(
    ir: &mut CadIr,
    index: &mut CompositeIndex,
    carrier: CompositeCarrier<'_>,
    ctx: &DecodeContext<'_>,
    sequences: &mut super::geometry::SourceSequences,
    losses: &mut Vec<LossNote>,
) -> Result<Option<EdgeId>, CodecError> {
    let Some(ends) =
        native_child_ends(ir, index, carrier.child_curves, carrier.join_tolerance, ctx)?
    else {
        return Ok(None);
    };
    let Some(senses) = joining_senses(&ends, carrier.join_tolerance) else {
        return Ok(None);
    };
    let reversed = senses
        .iter()
        .filter(|sense| **sense == Sense::Reversed)
        .count();
    let Ok(edge) = project_native_composite(
        ir,
        index,
        carrier,
        ends.into_iter().zip(senses),
        ctx,
        sequences,
    )?
    else {
        return Ok(None);
    };
    charge_reversed_child_composite(losses, carrier.entry, reversed, carrier.child_curves.len());
    Ok(Some(edge))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CompositePass {
    Standard,
    Type130Children,
}

fn has_type_130_child(
    sequence: u32,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    global_table: GlobalTable,
) -> bool {
    let Some(record) = records.get(&sequence).copied() else {
        return false;
    };
    let Some(child_count) = record
        .integer(1)
        .and_then(|value| usize::try_from(value).ok())
        .filter(|count| *count <= MAX_COMPOSITE_CHILDREN)
    else {
        return false;
    };
    (0..child_count).any(|index| {
        index
            .checked_add(2_usize)
            .and_then(|field| super::pointer(record, field))
            .and_then(|child_sequence| entries.get(child_sequence).copied())
            .is_some_and(|child| {
                child.entity_type == 130
                    && child.form == 0
                    && composite_child_type_allowed(child.entity_type, child.form, global_table)
            })
    })
}

pub(super) fn project(
    input: &mut WireProjectionInput<'_, '_>,
    pass: CompositePass,
) -> Result<WireProjectionOutcome, CodecError> {
    let WireProjectionInput {
        ir,
        directory,
        entries,
        records,
        global,
        ctx,
        sequences,
    } = input;
    let (directory, global, ctx) = (*directory, *global, *ctx);
    let (ir, sequences) = (&mut **ir, &mut **sequences);
    let only_type_130_children = pass == CompositePass::Type130Children;
    let outcome = WireProjectionOutcome::default();
    let composites = directory
        .iter()
        .filter(|entry| {
            entry.entity_type == 102
                && entry.form == 0
                && has_type_130_child(entry.sequence, entries, records, global.global_table())
                    == only_type_130_children
        })
        .collect::<Vec<_>>();
    if composites.is_empty() {
        return Ok(outcome);
    }
    let WireProjectionOutcome {
        mut decoded,
        mut losses,
        mut wire_edges,
        ..
    } = outcome;
    let mut procedural_admission = cadmpeg_ir::brep::procedural::ProceduralIndex::new(&ir.geometry);

    let mut index = CompositeIndex::from_ir(ir);
    let join_tolerance = global.minimum_resolution_mm();
    let referenced_pcurves = super::ownership::boundary_pcurve_sequences(directory, records);

    for entry in composites {
        let Some(use_flag) = entry
            .status
            .use_flag(global.global_table())
            .filter(|use_flag| {
                composite_use_flag_valid(*use_flag, global.global_table())
                    || (matches!(global.global_table(), GlobalTable::V4_0)
                        && *use_flag == UseFlag::Parametric
                        && referenced_pcurves.contains(&entry.sequence))
            })
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("Type 102 Entity Use Flag must be 00 in IGES 4.0"),
            );
            continue;
        };
        if matches!(global.global_table(), GlobalTable::V4_0) && use_flag == UseFlag::Parametric {
            super::push_attributed_loss(
                &mut losses,
                entry,
                IgesLossCode::DirectoryMetadataNoncanonical,
                format_args!(
                    "Directory D{} Type 102 uses Entity Use Flag 05 in IGES 4.0; geometry retained",
                    entry.sequence,
                ),
            );
        }
        if !entry.line_font.is_none_or(|font| {
            composite_line_font_valid(font, entry.status.hierarchy(), global.global_table())
        }) {
            super::push_attributed_loss(
                &mut losses,
                entry,
                IgesLossCode::DirectoryMetadataNoncanonical,
                format_args!(
                    "Directory D{} Type 102 Line Font must be nonzero in IGES 4.0 unless Hierarchy is 01; geometry retained",
                    entry.sequence,
                ),
            );
        }
        let Some(record) = super::require_geometry_record(records, entry, &mut losses) else {
            continue;
        };
        let Some(raw_child_count) = record.integer(1) else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("child count is invalid"),
            );
            continue;
        };
        let minimum_child_count = composite_minimum_child_count(global.global_table());
        let Some(child_count) = usize::try_from(raw_child_count)
            .ok()
            .filter(|count| (minimum_child_count..=MAX_COMPOSITE_CHILDREN).contains(count))
        else {
            super::push_geometry_loss(
                &mut losses,
                entry,
                if usize::try_from(raw_child_count)
                    .is_ok_and(|count| count > MAX_COMPOSITE_CHILDREN)
                {
                    Cause::Undecoded
                } else {
                    Cause::Unreadable
                },
                format_args!(
                    "child count is outside {minimum_child_count}..={MAX_COMPOSITE_CHILDREN}"
                ),
            );
            continue;
        };
        let mut child_sequences = Vec::new();
        let mut valid_child_pointers = true;
        for index in 0..child_count {
            let Some(field) = index.checked_add(2_usize) else {
                valid_child_pointers = false;
                break;
            };
            let Some(sequence) = super::pointer(record, field) else {
                valid_child_pointers = false;
                break;
            };
            child_sequences.push(sequence);
        }
        if !valid_child_pointers {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("child pointer list is invalid"),
            );
            continue;
        }
        let is_logical_connector = child_sequences.len() == 2
            && child_sequences.iter().all(|sequence| {
                entries
                    .get(*sequence)
                    .is_some_and(|child| child.entity_type == 132 && child.form == 0)
            });
        if !composite_logical_connector_use_valid(
            use_flag,
            is_logical_connector,
            global.global_table(),
        ) {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!(
                    "Type 102 logical connectors made of exactly two Type 132 Connect Points \
                     require Entity Use Flag 04 in IGES 5.0 and later"
                ),
            );
            continue;
        }
        let composite_transform = if entry.transform != 0 {
            let Some(transform) = super::require_geometry_transform(
                entry,
                entries,
                records,
                global,
                ctx,
                &mut losses,
            )?
            else {
                continue;
            };
            Some(transform)
        } else {
            None
        };
        if let Some(child) = child_sequences.iter().find(|sequence| {
            entries.get(**sequence).is_none_or(|child| {
                !composite_child_type_allowed(child.entity_type, child.form, global.global_table())
            })
        }) {
            super::push_geometry_loss_needing(
                &mut losses,
                entry,
                (!entries.contains_key(*child)).then_some(*child),
                Cause::Unreadable,
                format_args!(
                    "composite child is missing or outside the effective specification family"
                ),
            );
            continue;
        }
        for &child_sequence in &child_sequences {
            if let Some(child) = entries.get(child_sequence) {
                if !child.status.is_physically_dependent() {
                    super::push_attributed_loss(
                        &mut losses,
                        entry,
                        IgesLossCode::DirectoryMetadataNoncanonical,
                        format_args!(
                            "Directory D{} Type 102 child D{} is not marked physically dependent; retained",
                            entry.sequence, child_sequence,
                        ),
                    );
                }
            }
        }
        let point_context = CompositePointContext {
            entries,
            records,
            global,
            ctx,
            tolerance: join_tolerance,
        };
        let is_curve_sequence = |sequence: &u32| {
            entries
                .get(*sequence)
                .is_none_or(|entry| !composite_point_member(entry))
        };
        let mut curve_carriers = BTreeMap::new();
        for sequence in child_sequences.iter().copied().filter(is_curve_sequence) {
            if let Some(curve_id) =
                curve_carrier_id(sequence, entries, records, Type142CurveSpace::Model)
            {
                curve_carriers.insert(sequence, curve_id);
            }
        }
        if !composite_point_adjacency_valid(
            ctx,
            ir,
            &index,
            &child_sequences,
            &curve_carriers,
            &point_context,
        )? {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("point or connect-point adjacency is invalid"),
            );
            continue;
        }
        let curve_sequences: Vec<_> = child_sequences
            .iter()
            .copied()
            .filter(is_curve_sequence)
            .collect();
        if curve_sequences.is_empty() {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Undecoded,
                format_args!("composite has no parameterized curve constituent"),
            );
            continue;
        }
        let mut curve_ids = Vec::new();
        let mut missing_curve = false;
        for sequence in &curve_sequences {
            let Some(curve) = curve_carriers.get(sequence) else {
                missing_curve = true;
                break;
            };
            curve_ids.push(curve.clone());
        }
        if missing_curve {
            super::push_geometry_loss(
                &mut losses,
                entry,
                Cause::Unreadable,
                format_args!("a Type 142 constituent has no valid model-space curve pointer"),
            );
            continue;
        }
        let mut carrier = CompositeCarrier {
            entry,
            child_curves: &curve_ids,
            join_tolerance,
            missing_child: None,
            transform: composite_transform,
        };

        let mut children = Vec::new();
        let mut poles = 0;
        let mut child_refusal = None;
        for (curve_id, sequence) in curve_ids.iter().zip(&curve_sequences) {
            match bounded_nurbs_for_curve(ir, curve_id, Some(join_tolerance), ctx, Some(&index)) {
                Ok(Some((curve, range))) => {
                    if let Err(error) = add_child_poles(&mut poles, &curve) {
                        child_refusal = Some(CompositeRefusal::Other(error));
                        break;
                    }
                    children.push((curve, range, curve_id.clone()));
                }
                Ok(None) => {
                    if index.curve_by_id(ir, curve_id).is_none() {
                        carrier.missing_child = curve_carrier_sequence(
                            *sequence,
                            entries,
                            records,
                            Type142CurveSpace::Model,
                        );
                    }
                    child_refusal = Some(CompositeRefusal::NoChildCarrier);
                    break;
                }
                Err(error) => {
                    let error = error.non_resource()?;
                    child_refusal = Some(CompositeRefusal::Child(error));
                    break;
                }
            }
        }
        if let Some(reason) = child_refusal {
            let edge = project_degraded_composite(
                ir,
                &mut index,
                carrier,
                reason,
                ctx,
                sequences,
                &mut losses,
            )?;
            if let Some(edge) = edge {
                wire_edges.push(edge);
                decoded.insert(entry.sequence);
            }
            continue;
        }
        let concatenated = match concatenate_nurbs(ctx, children, Some(join_tolerance)) {
            Ok(Some(concatenated)) => Some(concatenated),
            Ok(None) => None,
            Err(error) => {
                let error = error.non_resource()?;
                let edge = project_degraded_composite(
                    ir,
                    &mut index,
                    carrier,
                    match error {
                        error @ CompositeCurveError::Carrier(_) => {
                            CompositeRefusal::JoinedCarrier(error)
                        }
                        error @ CompositeCurveError::Elevation(_) => {
                            CompositeRefusal::Elevation(error)
                        }
                        error => CompositeRefusal::Other(error),
                    },
                    ctx,
                    sequences,
                    &mut losses,
                )?;
                if let Some(edge) = edge {
                    wire_edges.push(edge);
                    decoded.insert(entry.sequence);
                }
                continue;
            }
        };
        let Some(ConcatenatedNurbs { nurbs, segments }) = concatenated else {
            if let Some(edge) = project_reversed_child_composite(
                ir,
                &mut index,
                carrier,
                ctx,
                sequences,
                &mut losses,
            )? {
                wire_edges.push(edge);
                decoded.insert(entry.sequence);
                continue;
            }
            let edge = project_ordered_composite(
                ir,
                &mut index,
                carrier,
                UNJOINED,
                ctx,
                sequences,
                &mut losses,
            )?;
            if let Some(edge) = edge {
                sequences.record_unjoined_composite(entry.sequence);
                wire_edges.push(edge);
                decoded.insert(entry.sequence);
                continue;
            }
            continue;
        };
        let nurbs = if let Some(transform) = composite_transform {
            let Some(transformed) = transform_nurbs_curve(nurbs, transform) else {
                super::push_geometry_loss(
                    &mut losses,
                    entry,
                    Cause::Undecoded,
                    format_args!("composite curve placement produces non-finite poles"),
                );
                continue;
            };
            transformed
        } else {
            nurbs
        };
        let cursor = segments.end();
        let Some(start) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, &nurbs, 0.0),
        )?)?
        else {
            let edge = project_degraded_composite(
                ir,
                &mut index,
                carrier,
                "its start cannot be evaluated",
                ctx,
                sequences,
                &mut losses,
            )?;
            if let Some(edge) = edge {
                wire_edges.push(edge);
                decoded.insert(entry.sequence);
                continue;
            }
            continue;
        };
        let Some(end) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::nurbs_curve_point_at(ctx, &nurbs, cursor),
        )?)?
        else {
            let edge = project_degraded_composite(
                ir,
                &mut index,
                carrier,
                "its end cannot be evaluated",
                ctx,
                sequences,
                &mut losses,
            )?;
            if let Some(edge) = edge {
                wire_edges.push(edge);
                decoded.insert(entry.sequence);
                continue;
            }
            continue;
        };
        let closed = super::geometry::points_coincide(
            start.get(),
            end.get(),
            global.minimum_resolution_mm(),
        );
        let staged = FreeEdge::stage(
            ctx,
            "iges_geometry_composites",
            entry,
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
            FreeSpan {
                start,
                end: (!closed).then_some(end),
                parameter_range: Some([0.0, cursor]),
                tolerance: None,
            },
        )?;
        index.add_edge(
            &staged.curve.id,
            ir.geometry.curves.len(),
            staged.ends(),
            staged.param_range(),
        );
        let curve_id = staged.curve.id.clone();
        let edge = staged.push(ir, sequences);
        let mut boundaries = vec![0.0];
        let mut components = Vec::new();
        for segment in segments.into_iter() {
            boundaries.push(segment.end);
            components.push(cadmpeg_ir::geometry::procedural_curves::CompoundComponent {
                parameter: segment.child_start,
                component: segment.child,
            });
        }

        if composite_transform.is_none() {
            ctx.charge_entities(1, "iges_geometry_composites")?;
            let _attached = procedural_admission.add(
                &mut ir.geometry,
                &curve_id,
                ProceduralCurve::new(
                    crate::ids::procedural_curve(&crate::ids::Stem::directory(entry.sequence)),
                    ProceduralCurveDefinition::Compound(
                        cadmpeg_ir::geometry::procedural_curves::CompoundCurveConstruction::try_new(
                            boundaries, components, None,
                        )
                        .map_err(cadmpeg_core::CodecError::malformed)?,
                    ),
                ),
            )?;
        }

        for child_sequence in &child_sequences {
            sequences.record_consumed_dependency(*child_sequence);
        }
        wire_edges.push(edge);
        decoded.insert(entry.sequence);
    }

    Ok(WireProjectionOutcome {
        decoded,
        losses,
        wire_edges,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests;
