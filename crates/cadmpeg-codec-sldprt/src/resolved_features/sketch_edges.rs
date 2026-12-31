//! Sketch entity projection from B-rep edges.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design_read::relations::{SketchConstraint, SketchConstraintDefinitionInput};
use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchId};
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::eval::degree_one::DegreeOneSpline;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::nurbs::homogeneous::RANGE_ROUNDING;
use cadmpeg_ir::geometry::pcurve::image::CurveImage;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::period::nearest_turn;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::numeric::planar::ellipse;
use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};
use cadmpeg_parasolid::xt::emitted::carrier::LINEAR_RESOLUTION_MM;
use std::collections::{BTreeMap, HashMap};
use std::f64::consts::{PI, TAU};

const EPS_SKETCH_EDGES_PROJECT_EDGE_E9: f64 = 1.0e-9;
const EPS_SKETCH_EDGES_NURBS_ENDPOINT_SNAP_MM: f64 = 1.0e-2;
const EPS_SKETCH_EDGES_NURBS_VERTEX_INVERSION_MM: f64 = 1.0e-2;
const EPS_SKETCH_EDGES_CONIC_CONTAINS_POINT_E9: f64 = 1.0e-9;

/// The point and the tolerance of each vertex.
pub(super) type PlacedVertices<'a> =
    HashMap<&'a cadmpeg_ir::ids::VertexId, (&'a cadmpeg_ir::ids::PointId, Option<f64>)>;

/// The distance from the curve of `edge` at which its vertices can lie. An
/// accurate vertex lies within half the linear resolution.
fn end_tolerance(
    edge: &cadmpeg_ir::topology::Edge,
    ends: &cadmpeg_ir::topology::EdgeEnds,
    vertices: &PlacedVertices<'_>,
) -> f64 {
    let of_vertex = |vertex| vertices.get(vertex)?.1;
    [of_vertex(&ends.start), of_vertex(&ends.end)]
        .into_iter()
        .chain([edge.tolerance.map(PositiveLength::get)])
        .flatten()
        .fold(LINEAR_RESOLUTION_MM / 2.0, f64::max)
}

#[derive(Clone, Copy)]
pub(super) struct EndpointConstraintSource<'a> {
    pub(super) sketch: &'a SketchId,
    pub(super) entities: &'a [SketchEntity],
    pub(super) block_offset: usize,
    pub(super) stream_ordinal: usize,
    pub(super) face_ordinal: usize,
}

pub(super) fn project_endpoint_constraints(
    source: EndpointConstraintSource<'_>,
    annotations: &mut Annotations,
    constraints: &mut Vec<SketchConstraint>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), cadmpeg_core::CodecError> {
    let EndpointConstraintSource {
        sketch,
        entities,
        block_offset,
        stream_ordinal,
        face_ordinal,
    } = source;
    let mut entities_by_endpoint = BTreeMap::<&str, Vec<(usize, &SketchEntity)>>::new();
    for entity in entities {
        if entity.endpoint_refs.len() != 2 {
            continue;
        }
        for (index, endpoint) in entity.endpoint_refs.iter().enumerate() {
            let sources = entities_by_endpoint.entry(endpoint).or_default();
            if !matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Circle { .. } | SketchGeometryDefinition::Point { .. }
            ) || !sources.iter().any(|(_, source)| source.id() == entity.id())
            {
                sources.push((index, entity));
            }
        }
    }
    for (endpoint, sources) in entities_by_endpoint {
        let Some((_, first)) = sources.first() else {
            continue;
        };
        if !sources.iter().any(|(_, entity)| entity.id() != first.id()) {
            continue;
        }
        let mut loci = Vec::new();
        let mut circles = Vec::new();
        for (index, entity) in sources {
            let id = entity.id().clone();
            match entity.geometry.definition() {
                SketchGeometryDefinition::Circle { .. } => circles.push(id),
                SketchGeometryDefinition::Point { .. } => loci.push(SketchLocus::Entity(id)),
                _ if index == 0 => loci.push(SketchLocus::Start(id)),
                _ => loci.push(SketchLocus::End(id)),
            }
        }
        let mut definitions = Vec::new();
        if let Some(point) = loci.first() {
            for entity in circles {
                definitions.push(SketchConstraintDefinitionInput::PointOnObject {
                    point: point.clone(),
                    entity,
                });
            }
        } else {
            losses.push(crate::loss::SldprtLossCode::SketchRelationUnprojected.note(format!(
                "Sketch {sketch} shared vertex {endpoint} has only circular entities; no point locus states the shared vertex."
            )));
        }
        if loci.len() > 1 {
            definitions.insert(0, SketchConstraintDefinitionInput::CoincidentLoci { loci });
        }
        for input in definitions {
            let id = SketchConstraintId::mint(format!(
                "sldprt:model:sketch-constraint#{block_offset}:{stream_ordinal}:{face_ordinal}:{}",
                constraints.len()
            ))
            .map_err(|error| CodecError::malformed(error.to_string()))?;
            let definition =
                crate::design_read::relations::SketchConstraintDefinition::try_from(input)
                    .map_err(|error| CodecError::malformed(error.to_string()))?;
            crate::annotations::derived(annotations, &id);
            constraints.push(SketchConstraint {
                id,
                sketch: sketch.clone(),
                definition,
                driving: None,
                native_ref: None,
            });
        }
    }
    Ok(())
}

pub(super) fn nurbs_edge_trim_range(
    ctx: &DecodeContext<'_>,
    edge: &cadmpeg_ir::topology::Edge,
    vertices: &PlacedVertices<'_>,
    points: &HashMap<&cadmpeg_ir::ids::PointId, Point3>,
    curves: &HashMap<&cadmpeg_ir::ids::CurveId, &CurveGeometry>,
) -> Result<Option<[f64; 2]>, CodecError> {
    if let Some(range) = edge
        .param_range()
        .map(cadmpeg_ir::scalar::FiniteVector::get)
        .filter(|[start, end]| start != end)
    {
        return Ok(Some(range));
    }
    let Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs))) =
        edge.curve().and_then(|id| curves.get(id).copied())
    else {
        return Ok(None);
    };
    if nurbs.periodic() {
        return Ok(None);
    }
    let Some(ends) = &edge.ends else {
        return Ok(None);
    };
    let (Some((start_vertex, _)), Some((end_vertex, _))) =
        (vertices.get(&ends.start), vertices.get(&ends.end))
    else {
        return Ok(None);
    };
    let (Some(start_point), Some(end_point)) = (points.get(start_vertex), points.get(end_vertex))
    else {
        return Ok(None);
    };
    let tolerance =
        end_tolerance(edge, ends, vertices).max(EPS_SKETCH_EDGES_NURBS_VERTEX_INVERSION_MM);
    if let Some(polyline) = DegreeOneSpline::of(nurbs) {
        let place = |point| Some(polyline.only_foot(point, |_| tolerance)?.parameter);
        if let (Some(start), Some(end)) = (place(*start_point), place(*end_point)) {
            return Ok((start != end).then_some([start, end]));
        }
    }
    let Some(domain) = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs) else {
        return Ok(None);
    };
    let [lower, upper] = domain.endpoints();
    for (start_seed, end_seed) in [(lower, upper), (upper, lower)] {
        let start = invert_nurbs_vertex(ctx, nurbs, *start_point, tolerance, start_seed)?;
        let end = invert_nurbs_vertex(ctx, nurbs, *end_point, tolerance, end_seed)?;
        let (Some(start), Some(end)) = (start, end) else {
            continue;
        };
        if start != end {
            return Ok(Some([start, end]));
        }
    }
    Ok(None)
}

fn invert_nurbs_vertex(
    ctx: &DecodeContext<'_>,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    point: Point3,
    tolerance: f64,
    seed: f64,
) -> Result<Option<f64>, CodecError> {
    Ok(
        cadmpeg_ir::eval::nurbs_curve_parameter_near_point(ctx, curve, point, tolerance, seed)?
            .map(cadmpeg_ir::scalar::FiniteReal::get),
    )
}

/// The counterclockwise range of the part of a conic that `edge` runs from the
/// parameter `start` to the parameter `end` of the sketch plane, and whether
/// the edge runs it from its low end. A negative `handedness` states that the
/// parameters of the edge run clockwise in the plane.
fn ccw_edge_range(
    [start, end]: [f64; 2],
    edge: &cadmpeg_ir::topology::Edge,
    handedness: f64,
) -> Option<(bool, [f64; 2])> {
    let sweep = edge
        .param_range()
        .map(cadmpeg_ir::scalar::FiniteVector::get)
        .filter(|[start, end]| start != end)
        .map(|[start, end]| end - start);
    let hand = if handedness < 0.0 { -1.0 } else { 1.0 };
    let start_aligned = sweep.unwrap_or(1.0) * hand >= 0.0;
    let (low, high) = if start_aligned {
        (start, end)
    } else {
        (end, start)
    };
    let turn = |high: f64| f64::rem_euclid(high - low, TAU);
    let high = match sweep {
        Some(sweep) => {
            let nearest = nearest_turn(high, low + sweep.abs(), TAU);
            if nearest > low {
                nearest
            } else if turn(nearest) > 0.0 {
                low + turn(nearest)
            } else {
                low + TAU
            }
        }
        None if turn(high) > 0.0 => low + turn(high),
        None => return None,
    };
    Some((start_aligned, [low, high]))
}

pub(super) fn project_edge(
    edge: &cadmpeg_ir::topology::Edge,
    vertices: &PlacedVertices<'_>,
    points: &HashMap<&cadmpeg_ir::ids::PointId, Point3>,
    curves: &HashMap<&cadmpeg_ir::ids::CurveId, &CurveGeometry>,
    plane: &PlaneSurface,
    nurbs_trim: Option<[f64; 2]>,
    refusal: &mut cadmpeg_parasolid::xt::emitted::lane_refusal::LaneRefusals,
) -> Option<(SketchGeometry, bool)> {
    let project = |point: Point3| plane.project(point).0;
    let ends = edge.ends.as_ref()?;
    let start = project(*points.get(vertices.get(&ends.start)?.0)?);
    let end = project(*points.get(vertices.get(&ends.end)?.0)?);
    let line = || SketchGeometry::try_from(SketchGeometryDefinition::Line { start, end }).ok();
    if let Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs))) =
        edge.curve().and_then(|id| curves.get(id).copied())
    {
        let clamped = nurbs_trim.and_then(|[start, end]| {
            nurbs
                .restricted([start.min(end), start.max(end)], RANGE_ROUNDING)
                .ok()
        });
        let nurbs_trim = nurbs_trim.filter(|_| clamped.is_some());
        let whole = nurbs.periodic() || ends.start == ends.end;
        let Some(nurbs) = clamped.as_ref().or_else(|| whole.then_some(nurbs)) else {
            return line().map(|geometry| (geometry, true));
        };
        let last_index = nurbs.pole_count().checked_sub(1)?;
        let [first, last] = [
            nurbs.pole_rows().point_at(0)?,
            nurbs.pole_rows().point_at(last_index)?,
        ]
        .map(|pole| project(pole.get()));
        let distance = |left: Point2, right: Point2| (left.u - right.u).hypot(left.v - right.v);
        let start_aligned = nurbs_trim.map_or_else(
            || {
                !(distance(first, end) < distance(first, start)
                    && distance(last, start) < distance(last, end))
            },
            |[start, end]| start <= end,
        );
        let (first_target, last_target) = if start_aligned {
            (start, end)
        } else {
            (end, start)
        };
        let snapped = |pole: Point2, target: Point2| {
            let snaps = nurbs_trim.is_some()
                || (!nurbs.periodic()
                    && distance(pole, target) <= EPS_SKETCH_EDGES_NURBS_ENDPOINT_SNAP_MM);
            if snaps {
                target
            } else {
                pole
            }
        };
        let mut index = 0_usize;
        let projected = PcurveNurbs::project(nurbs, |pole| {
            let pole = match index {
                0 => snapped(first, first_target),
                index if index == last_index => snapped(last, last_target),
                _ => project(pole),
            };
            if let Some(next) = index.checked_add(1_usize) {
                index = next;
            }
            pole
        });
        return match projected {
            Ok(nurbs) => Some((SketchGeometry::nurbs(nurbs), start_aligned)),
            Err(error) => {
                refusal.note(
                    format_args!("sldprt projected sketch edge {}", edge.id),
                    &error,
                );
                None
            }
        };
    }
    let geometry = match edge.curve().and_then(|id| curves.get(id).copied()) {
        Some(CurveGeometry::Solved(
            curve @ (SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)),
        )) => {
            let tolerance = end_tolerance(edge, ends, vertices);
            let image = plane.image(curve).ok().flatten();
            let conic =
                image.and_then(|image| project_conic(&image, edge, [start, end], tolerance));
            if conic.is_some() {
                return conic;
            }
            line()
        }
        None if ends.start == ends.end => {
            SketchGeometry::try_from(SketchGeometryDefinition::Point { position: start }).ok()
        }
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(_))) | None => line(),
        Some(other) => cadmpeg_core::text::NonBlankString::new(format!("{other:?}"))
            .map(SketchGeometry::native),
    };
    geometry.map(|geometry| (geometry, true))
}

/// The part of a conic of the sketch plane that `edge` runs between `ends`, and
/// whether the edge runs it counterclockwise. `None` where the conic leaves the
/// plane or misses an end.
fn project_conic(
    image: &CurveImage,
    edge: &cadmpeg_ir::topology::Edge,
    [start, end]: [Point2; 2],
    tolerance: f64,
) -> Option<(SketchGeometry, bool)> {
    let circular = matches!(image.pcurve, PcurveGeometry::Circle(_));
    let (center, x, y, [major, minor]) = match &image.pcurve {
        PcurveGeometry::Circle(circle) => {
            let radius = circle.radius().get();
            (
                circle.center(),
                circle.x_axis(),
                circle.y_axis(),
                [radius; 2],
            )
        }
        PcurveGeometry::Ellipse(ellipse) => (
            ellipse.center(),
            ellipse.x_axis(),
            ellipse.y_axis(),
            [ellipse.major_radius().get(), ellipse.minor_radius().get()],
        ),
        _ => return None,
    };
    let [center, x, y] = [center.get(), x.get(), y.get()];
    let widest = major.max(minor);
    let near = tolerance.max(widest * EPS_SKETCH_EDGES_CONIC_CONTAINS_POINT_E9);
    if image.departure.of_circle(widest) > near || (!circular && major.min(minor) <= tolerance) {
        return None;
    }
    let parameter = |point: Point2| {
        if circular {
            return circle_contains_point(center, major, point, near)
                .then(|| (point.v - center.v).atan2(point.u - center.u));
        }
        let nearest = ellipse::parameter(point, center, [x.u, x.v], [major, minor], near)?;
        Some(if nearest > PI { nearest - TAU } else { nearest })
    };
    let parameters = [parameter(start)?, parameter(end)?];
    let closed = (start.u - end.u).hypot(start.v - end.v) <= EPS_SKETCH_EDGES_PROJECT_EDGE_E9;
    let (start_aligned, bounds) = if closed {
        (true, None)
    } else {
        let handedness = x.u * y.v - x.v * y.u;
        let (start_aligned, [low, high]) = ccw_edge_range(parameters, edge, handedness)?;
        (start_aligned, Some([Angle::new(low)?, Angle::new(high)?]))
    };
    let definition = match (circular, bounds) {
        (true, None) => SketchGeometryDefinition::Circle {
            center,
            radius: Length::new(major)?,
        },
        (true, Some([start_angle, end_angle])) => SketchGeometryDefinition::Arc {
            center,
            radius: Length::new(major)?,
            start_angle,
            end_angle,
        },
        (false, bounds) => SketchGeometryDefinition::Ellipse {
            center,
            major_angle: Angle::new(x.v.atan2(x.u))?,
            radii: crate::design_read::sketches::EllipseRadii {
                major_radius: Length::new(major)?,
                minor_radius: Length::new(minor)?,
            },
            bounds,
        },
    };
    Some((SketchGeometry::try_from(definition).ok()?, start_aligned))
}

fn circle_contains_point(center: Point2, radius: f64, point: Point2, tolerance: f64) -> bool {
    ((point.u - center.u).hypot(point.v - center.v) - radius).abs() <= tolerance
}

#[cfg(test)]
mod sketch_edges_tests;
