//! Sketch entity projection from B-rep edges.

use crate::design_read::relations::{SketchConstraint, SketchConstraintDefinitionInput};
use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::Annotations;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchId};
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use std::collections::{BTreeMap, HashMap};

const EPS_SKETCH_EDGES_PROJECT_EDGE_E9: f64 = 1.0e-9;
/// Largest distance at which a projected NURBS endpoint snaps to its edge vertex.
const EPS_SKETCH_EDGES_NURBS_ENDPOINT_SNAP_MM: f64 = 1.0e-2;
/// Smallest distance within which an edge vertex inverts onto its NURBS carrier.
const EPS_SKETCH_EDGES_NURBS_VERTEX_INVERSION_MM: f64 = 1.0e-2;
const EPS_SKETCH_EDGES_CIRCLE_CONTAINS_POINT_E9: f64 = 1.0e-9;
const EPS_SKETCH_EDGES_ELLIPSE_CONTAINS_POINT_E9: f64 = 1.0e-9;

/// The projection tolerance of one edge projected onto a sketch plane.
///
/// The projection resolves to [`EPS_SKETCH_EDGES_PROJECT_EDGE_E9`]. An edge
/// that states a finer tolerance, or no tolerance, projects at that bound.
#[derive(Debug, Clone, Copy)]
struct EdgeProjectionTolerance(f64);

impl EdgeProjectionTolerance {
    /// The projection tolerance of `edge`.
    fn of(edge: &cadmpeg_ir::topology::Edge) -> Self {
        Self(
            edge.tolerance
                .map_or(EPS_SKETCH_EDGES_PROJECT_EDGE_E9, |stated| {
                    stated.get().max(EPS_SKETCH_EDGES_PROJECT_EDGE_E9)
                }),
        )
    }

    /// The tolerance value.
    fn get(self) -> f64 {
        self.0
    }
}

/// The sketch and the source position whose shared endpoints become constraints.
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

/// The sketch plane a projection maps model space onto.
///
/// The origin and the two in-plane axes are one frame: a projection reads
/// all three together or none of them.
#[derive(Debug, Clone, Copy)]
pub(super) struct SketchPlaneFrame {
    /// Plane origin in model space.
    pub(super) origin: Point3,
    /// In-plane u direction.
    pub(super) u_axis: Vector3,
    /// In-plane v direction.
    pub(super) v_axis: Vector3,
}

/// The edge parameter interval on its NURBS carrier, as
/// `[start vertex parameter, end vertex parameter]`.
pub(super) fn nurbs_edge_trim_range(
    ctx: &DecodeContext<'_>,
    edge: &cadmpeg_ir::topology::Edge,
    vertices: &HashMap<&cadmpeg_ir::ids::VertexId, &cadmpeg_ir::ids::PointId>,
    vertex_tolerances: &HashMap<&cadmpeg_ir::ids::VertexId, Option<f64>>,
    points: &HashMap<&cadmpeg_ir::ids::PointId, Point3>,
    curves: &HashMap<&cadmpeg_ir::ids::CurveId, &CurveGeometry>,
) -> Result<Option<[f64; 2]>, CodecError> {
    if let Some(range) = edge
        .param_range()
        .map(cadmpeg_ir::units::FiniteVector::get)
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
    let (Some(start_vertex), Some(end_vertex)) =
        (vertices.get(&ends.start), vertices.get(&ends.end))
    else {
        return Ok(None);
    };
    let (Some(start_point), Some(end_point)) = (points.get(start_vertex), points.get(end_vertex))
    else {
        return Ok(None);
    };
    let vertex_tolerance = |vertex: &cadmpeg_ir::ids::VertexId| {
        vertex_tolerances
            .get(vertex)
            .copied()
            .flatten()
            .unwrap_or(0.0)
    };
    let tolerance = EdgeProjectionTolerance::of(edge)
        .get()
        .max(vertex_tolerance(&ends.start))
        .max(vertex_tolerance(&ends.end))
        .max(EPS_SKETCH_EDGES_NURBS_VERTEX_INVERSION_MM);
    if nurbs.degree() == 1 {
        let (Some(start), Some(end)) = (
            degree_one_nurbs_parameter(nurbs, *start_point, tolerance),
            degree_one_nurbs_parameter(nurbs, *end_point, tolerance),
        ) else {
            return Ok(None);
        };
        return Ok((start != end).then_some([start, end]));
    }
    let Some(domain) = cadmpeg_ir::eval::nurbs_curve_parameter_domain(nurbs) else {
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

/// The parameter of `point` on a degree-one NURBS curve within `tolerance`.
fn degree_one_nurbs_parameter(
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    point: Point3,
    tolerance: f64,
) -> Option<f64> {
    if curve.degree() != 1 || curve.periodic() {
        return None;
    }
    let knots = curve.knots();
    let (poles, weights): (Vec<Point3>, Option<Vec<f64>>) = match curve.pole_rows() {
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } => {
            (points.iter().map(|point| point.get()).collect(), None)
        }
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { points } => (
            points.iter().map(|point| point.point.get()).collect(),
            Some(points.iter().map(|point| point.weight.get()).collect()),
        ),
    };
    if poles.len() < 2 || knots.len() != poles.len().checked_add(2)? {
        return None;
    }
    let mut best: Option<(f64, f64)> = None;
    for index in 0..poles.len() - 1 {
        let [start, end] = [knots.get(index + 1)?, knots.get(index + 2)?];
        if !start.is_finite() || !end.is_finite() || start >= end {
            continue;
        }
        let origin = poles[index];
        let direction = cadmpeg_ir::math::Vector3::new(
            poles[index + 1].x - origin.x,
            poles[index + 1].y - origin.y,
            poles[index + 1].z - origin.z,
        );
        let length_squared =
            direction.x * direction.x + direction.y * direction.y + direction.z * direction.z;
        if !length_squared.is_finite() || length_squared <= tolerance * tolerance {
            continue;
        }
        let offset = cadmpeg_ir::math::Vector3::new(
            point.x - origin.x,
            point.y - origin.y,
            point.z - origin.z,
        );
        let fraction = (offset.x * direction.x + offset.y * direction.y + offset.z * direction.z)
            / length_squared;
        if !fraction.is_finite() {
            continue;
        }
        let fraction = fraction.clamp(0.0, 1.0);
        let foot = cadmpeg_ir::math::Point3::new(
            origin.x + fraction * direction.x,
            origin.y + fraction * direction.y,
            origin.z + fraction * direction.z,
        );
        let distance = (point.x - foot.x)
            .hypot(point.y - foot.y)
            .hypot(point.z - foot.z);
        if distance > tolerance {
            continue;
        }
        let local = match &weights {
            None => fraction,
            Some(weights) => {
                let first = weights[index];
                let second = weights[index + 1];
                let denominator = second * (1.0 - fraction) + fraction * first;
                if !denominator.is_finite() || denominator == 0.0 {
                    continue;
                }
                fraction * first / denominator
            }
        };
        let parameter = start + local * (end - start);
        if !parameter.is_finite() {
            continue;
        }
        if best.is_none_or(|(best_distance, _)| distance < best_distance) {
            best = Some((distance, parameter));
        }
    }
    best.map(|(_, parameter)| parameter)
}

/// Positive when the carrier parameter turns counter-clockwise in the sketch plane.
fn projected_handedness(
    axis: Vector3,
    reference: Vector3,
    u_axis: Vector3,
    v_axis: Vector3,
) -> f64 {
    let perpendicular = axis.cross(reference);
    let projected_reference = (reference.dot(u_axis), reference.dot(v_axis));
    let projected_perpendicular = (perpendicular.dot(u_axis), perpendicular.dot(v_axis));
    projected_reference.0 * projected_perpendicular.1
        - projected_reference.1 * projected_perpendicular.0
}

pub(super) fn project_edge(
    edge: &cadmpeg_ir::topology::Edge,
    vertices: &HashMap<&cadmpeg_ir::ids::VertexId, &cadmpeg_ir::ids::PointId>,
    points: &HashMap<&cadmpeg_ir::ids::PointId, Point3>,
    curves: &HashMap<&cadmpeg_ir::ids::CurveId, &CurveGeometry>,
    frame: SketchPlaneFrame,
    nurbs_trim: Option<[f64; 2]>,
    refusal: &mut cadmpeg_parasolid::xt::emitted::lane_refusal::LaneRefusals,
) -> Option<(SketchGeometry, bool)> {
    let SketchPlaneFrame {
        origin,
        u_axis,
        v_axis,
    } = frame;
    let ends = edge.ends.as_ref()?;
    let start_point = points.get(vertices.get(&ends.start)?)?;
    let start = project_point(*start_point, origin, u_axis, v_axis);
    let end_point = points.get(vertices.get(&ends.end)?)?;
    let end = project_point(*end_point, origin, u_axis, v_axis);
    let line = || SketchGeometry::try_from(SketchGeometryDefinition::Line { start, end }).ok();
    let tolerance = EdgeProjectionTolerance::of(edge).get();
    if let Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs))) =
        edge.curve().and_then(|id| curves.get(id).copied())
    {
        let clamped = nurbs_trim.and_then(|[start, end]| {
            cadmpeg_parasolid::xt::emitted::project::nurbs::clamp_nurbs_curve_to_domain(
                nurbs,
                [start.min(end), start.max(end)],
            )
            .ok()
            .flatten()
        });
        let nurbs_trim = nurbs_trim.filter(|_| clamped.is_some());
        let whole = nurbs.periodic() || ends.start == ends.end;
        let Some(nurbs) = clamped.as_ref().or_else(|| whole.then_some(nurbs)) else {
            return line().map(|geometry| (geometry, true));
        };
        let knots = nurbs.knots().clone();
        let mut projected = Vec::new();
        match nurbs.pole_rows() {
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } => {
                projected.extend(
                    points
                        .iter()
                        .map(|point| project_point(point.get(), origin, u_axis, v_axis)),
                );
            }
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { points } => {
                projected.extend(
                    points
                        .iter()
                        .map(|point| project_point(point.point.get(), origin, u_axis, v_axis)),
                );
            }
        }
        let weights = match nurbs.pole_rows() {
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { .. } => None,
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { points } => {
                Some(points.iter().map(|point| point.weight).collect())
            }
        };
        let distance = |left: Point2, right: Point2| (left.u - right.u).hypot(left.v - right.v);
        let start_aligned = nurbs_trim.map_or_else(
            || match (projected.first(), projected.last()) {
                (Some(first), Some(last)) => {
                    !(distance(*first, end) < distance(*first, start)
                        && distance(*last, start) < distance(*last, end))
                }
                _ => true,
            },
            |[start, end]| start <= end,
        );
        let (first_target, last_target) = if start_aligned {
            (start, end)
        } else {
            (end, start)
        };
        let snaps = |pole: Point2, target: Point2| {
            nurbs_trim.is_some()
                || (!nurbs.periodic()
                    && distance(pole, target) <= EPS_SKETCH_EDGES_NURBS_ENDPOINT_SNAP_MM)
        };
        if let Some(first) = projected.first_mut() {
            if snaps(*first, first_target) {
                *first = first_target;
            }
        }
        if let Some(last) = projected.last_mut() {
            if snaps(*last, last_target) {
                *last = last_target;
            }
        }
        return match cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_checked_lanes(
            nurbs.degree(),
            knots,
            projected,
            weights,
            nurbs.periodic(),
        ) {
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
    let curve = edge.curve().and_then(|id| curves.get(id).copied());
    let native = match curve {
        Some(CurveGeometry::Solved(
            SolvedCurveGeometry::Circle(_)
            | SolvedCurveGeometry::Ellipse(_)
            | SolvedCurveGeometry::Line(_)
            | SolvedCurveGeometry::Nurbs(_),
        ))
        | None => None,
        Some(other) => cadmpeg_core::text::NonBlankString::new(format!("{other:?}"))
            .map(SketchGeometry::native),
    };
    let mut start_aligned = true;
    let projected = (|| match curve {
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve))) => {
            let center = circle_curve.center().get();
            let radius = circle_curve.radius();
            let center = project_point(center, origin, u_axis, v_axis);
            if !circle_contains_point(center, radius, start, tolerance)
                || !circle_contains_point(center, radius, end, tolerance)
            {
                return line();
            }
            if (start.u - end.u).hypot(start.v - end.v) <= EPS_SKETCH_EDGES_PROJECT_EDGE_E9 {
                Some(
                    SketchGeometry::try_from(SketchGeometryDefinition::Circle {
                        center,
                        radius: cadmpeg_ir::scalar::Length::from(circle_curve.radius()),
                    })
                    .ok()?,
                )
            } else {
                let handedness = projected_handedness(
                    *circle_curve.frame().axis().as_raw(),
                    *circle_curve.frame().reference().as_raw(),
                    u_axis,
                    v_axis,
                );
                let (arc_start_aligned, start_angle, end_angle) = match edge
                    .param_range()
                    .map(cadmpeg_ir::units::FiniteVector::get)
                    .filter(|[start, end]| start != end)
                {
                    Some([start_parameter, end_parameter]) => {
                        let signed_sweep = if handedness < 0.0 {
                            -(end_parameter - start_parameter)
                        } else {
                            end_parameter - start_parameter
                        };
                        let arc_start_aligned = signed_sweep >= 0.0;
                        let (ccw_start, ccw_end) = if arc_start_aligned {
                            (start, end)
                        } else {
                            (end, start)
                        };
                        let start_angle = (ccw_start.v - center.v).atan2(ccw_start.u - center.u);
                        let end_raw = (ccw_end.v - center.v).atan2(ccw_end.u - center.u);
                        let end_nearest = nearest_turn(end_raw, start_angle + signed_sweep.abs());
                        let end_angle = if end_nearest > start_angle {
                            end_nearest
                        } else {
                            let wrap =
                                (end_nearest - start_angle).rem_euclid(std::f64::consts::TAU);
                            start_angle
                                + if wrap > 0.0 {
                                    wrap
                                } else {
                                    std::f64::consts::TAU
                                }
                        };
                        (arc_start_aligned, start_angle, end_angle)
                    }
                    None => {
                        let arc_start_aligned = handedness >= 0.0;
                        let (ccw_start, ccw_end) = if arc_start_aligned {
                            (start, end)
                        } else {
                            (end, start)
                        };
                        let start_angle = (ccw_start.v - center.v).atan2(ccw_start.u - center.u);
                        let end_raw = (ccw_end.v - center.v).atan2(ccw_end.u - center.u);
                        let sweep = (end_raw - start_angle).rem_euclid(std::f64::consts::TAU);
                        if sweep <= 0.0 {
                            return line();
                        }
                        (arc_start_aligned, start_angle, start_angle + sweep)
                    }
                };
                start_aligned = arc_start_aligned;
                Some(
                    SketchGeometry::try_from(SketchGeometryDefinition::Arc {
                        center,
                        radius: cadmpeg_ir::scalar::Length::from(circle_curve.radius()),
                        start_angle: cadmpeg_ir::scalar::Angle::new(start_angle)?,
                        end_angle: cadmpeg_ir::scalar::Angle::new(end_angle)?,
                    })
                    .ok()?,
                )
            }
        }
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve))) => {
            let center = ellipse_curve.center().get();
            let major_direction = ellipse_curve.frame().reference().as_raw();
            let major_radius = ellipse_curve.major_radius().get();
            let minor_radius = ellipse_curve.minor_radius().get();
            let center = project_point(center, origin, u_axis, v_axis);
            let major_u = major_direction.dot(u_axis);
            let major_v = major_direction.dot(v_axis);
            let major_angle = major_v.atan2(major_u);
            if !ellipse_contains_point(
                center,
                major_angle,
                ellipse_curve.major_radius(),
                ellipse_curve.minor_radius(),
                start,
                tolerance,
            ) || !ellipse_contains_point(
                center,
                major_angle,
                ellipse_curve.major_radius(),
                ellipse_curve.minor_radius(),
                end,
                tolerance,
            ) {
                return line();
            }
            let full = (start.u - end.u).hypot(start.v - end.v) <= EPS_SKETCH_EDGES_PROJECT_EDGE_E9;
            let parameter = |point: Point2| {
                let du = point.u - center.u;
                let dv = point.v - center.v;
                let major_component = du * major_angle.cos() + dv * major_angle.sin();
                let minor_component = -du * major_angle.sin() + dv * major_angle.cos();
                (minor_component / minor_radius).atan2(major_component / major_radius)
            };
            let parameters = edge
                .param_range()
                .map(cadmpeg_ir::units::FiniteVector::get)
                .filter(|[start, end]| start != end);
            let handedness = projected_handedness(
                *ellipse_curve.frame().axis().as_raw(),
                *major_direction,
                u_axis,
                v_axis,
            );
            let hand = if handedness < 0.0 { -1.0 } else { 1.0 };
            Some(
                SketchGeometry::try_from(SketchGeometryDefinition::Ellipse {
                    center,
                    major_angle: cadmpeg_ir::scalar::Angle::new(major_angle)?,
                    radii: crate::design_read::sketches::EllipseRadii {
                        major_radius: cadmpeg_ir::scalar::Length::from(
                            ellipse_curve.major_radius(),
                        ),
                        minor_radius: cadmpeg_ir::scalar::Length::from(
                            ellipse_curve.minor_radius(),
                        ),
                    },
                    bounds: if full {
                        None
                    } else {
                        let start_parameter = parameter(start);
                        let end_parameter = parameters.map_or_else(
                            || parameter(end),
                            |range| {
                                nearest_turn(
                                    parameter(end),
                                    start_parameter + hand * (range[1] - range[0]),
                                )
                            },
                        );
                        Some([
                            cadmpeg_ir::scalar::Angle::new(start_parameter)?,
                            cadmpeg_ir::scalar::Angle::new(end_parameter)?,
                        ])
                    },
                })
                .ok()?,
            )
        }
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))) => None,
        None if ends.start == ends.end => Some(
            SketchGeometry::try_from(SketchGeometryDefinition::Point { position: start }).ok()?,
        ),
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(_))) | None => line(),
        Some(_) => native,
    })();
    projected.map(|geometry| (geometry, start_aligned))
}

/// The angle congruent to `angle` modulo a full turn that lies nearest `target`.
fn nearest_turn(angle: f64, target: f64) -> f64 {
    angle + std::f64::consts::TAU * ((target - angle) / std::f64::consts::TAU).round()
}

fn circle_contains_point(
    center: Point2,
    radius: cadmpeg_ir::scalar::PositiveLength,
    point: Point2,
    tolerance: f64,
) -> bool {
    let radius = radius.get();
    let distance = (point.u - center.u).hypot(point.v - center.v);
    distance.is_finite()
        && (distance - radius.abs()).abs()
            <= tolerance.max(radius.abs() * EPS_SKETCH_EDGES_CIRCLE_CONTAINS_POINT_E9)
}

fn ellipse_contains_point(
    center: Point2,
    major_angle: f64,
    major_radius: cadmpeg_ir::scalar::PositiveLength,
    minor_radius: cadmpeg_ir::scalar::PositiveLength,
    point: Point2,
    tolerance: f64,
) -> bool {
    let major_radius = major_radius.get();
    let minor_radius = minor_radius.get();
    if major_radius.abs() <= tolerance || minor_radius.abs() <= tolerance {
        return false;
    }
    let du = point.u - center.u;
    let dv = point.v - center.v;
    let major = du * major_angle.cos() + dv * major_angle.sin();
    let minor = -du * major_angle.sin() + dv * major_angle.cos();
    let parameter = (minor / minor_radius).atan2(major / major_radius);
    let reconstructed = Point2::new(
        center.u + major_radius * parameter.cos() * major_angle.cos()
            - minor_radius * parameter.sin() * major_angle.sin(),
        center.v
            + major_radius * parameter.cos() * major_angle.sin()
            + minor_radius * parameter.sin() * major_angle.cos(),
    );
    let distance = (point.u - reconstructed.u).hypot(point.v - reconstructed.v);
    distance.is_finite()
        && distance
            <= tolerance.max(
                major_radius.abs().max(minor_radius.abs())
                    * EPS_SKETCH_EDGES_ELLIPSE_CONTAINS_POINT_E9,
            )
}

pub(super) fn project_point(
    point: Point3,
    origin: Point3,
    u_axis: Vector3,
    v_axis: Vector3,
) -> Point2 {
    let delta = Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
    Point2::new(delta.dot(u_axis), delta.dot(v_axis))
}

#[cfg(test)]
mod sketch_edges_tests;
