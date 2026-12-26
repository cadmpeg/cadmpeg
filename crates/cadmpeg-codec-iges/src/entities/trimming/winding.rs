// SPDX-License-Identifier: Apache-2.0
//! Traversal direction of a face boundary about its support normal.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::eval::foot::{surface_foot, FootAxis, FootJet, FootSearch};
use cadmpeg_ir::geometry::nurbs::bezier::value;
use cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Sense;

use super::super::nurbs_controls::{bezier_blends, bezier_span_count, MAX_BEZIER_BLENDS};
use super::{BoundaryItem, BOUNDARY_GAP_FRACTION};

const BOUNDARY_WINDING_SAMPLES: u32 = 64;

const CURVED_MODEL_BOUNDARY_SAMPLES: u32 = 32;

const PROCEDURAL_SEED_GRID: u32 = 5;

const PROCEDURAL_FOOT_STEPS: usize = 24;

const PROCEDURAL_FOOT_TRIALS: usize = 8;

const PARAMETER_RING_CLOSURE_FRACTION: f64 = 1.0e-2;

const BOUNDARY_AREA_DEGENERATE_FRACTION: f64 = 1.0e-9;

const RING_ORDER_TIE_FRACTION: f64 = 1.0e-9;

/// Equal steps inside a Bézier span of degree three or more at which the
/// span is evaluated for the extremes it attains.
const BRACKET_SPAN_SAMPLES: u32 = 16;

/// Equal steps along the end isocurve of a support that may be one point.
const ISOCURVE_COLLAPSE_STEPS: u32 = 8;

#[cfg(test)]
thread_local! {
    pub(super) static TURN_CLOSURE_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

const TURN_JUMP_FRACTION: f64 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::entities) enum BoundaryWinding {
    Kept,
    Reversed,
    Unresolved(&'static str),
}

#[derive(Debug, Clone, Copy)]
struct SignedArea {
    twice: f64,
    extent: f64,
}

impl SignedArea {
    fn degenerate(self) -> bool {
        !(self.twice.is_finite() && self.extent.is_finite())
            || self.twice.abs() <= BOUNDARY_AREA_DEGENERATE_FRACTION * self.extent * self.extent
    }
}

fn sample_parameters_with([start, end]: [f64; 2], steps: u32) -> impl Iterator<Item = f64> {
    (0..=steps).map(move |step| start + (end - start) * f64::from(step) / f64::from(steps))
}

fn sample_parameters(range: [f64; 2]) -> impl Iterator<Item = f64> {
    sample_parameters_with(range, BOUNDARY_WINDING_SAMPLES)
}

pub(super) fn polygon_signed_area_twice(points: &[[f64; 2]]) -> f64 {
    let Some(origin) = points.first().copied() else {
        return 0.0;
    };
    let mut area = 0.0;
    for (index, point) in points.iter().enumerate() {
        let next = points[(index + 1) % points.len()];
        let (a, b) = (
            [point[0] - origin[0], point[1] - origin[1]],
            [next[0] - origin[0], next[1] - origin[1]],
        );
        area += a[0] * b[1] - a[1] * b[0];
    }
    area
}

/// The one axis on which `support` closes, with the parameter length of one
/// turn around it, or none where the support closes on no axis or on both.
fn support_turn(
    support: &SolvedSurfaceGeometry,
    stated: [Option<[f64; 2]>; 2],
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(usize, f64)>, CodecError> {
    #[cfg(test)]
    TURN_CLOSURE_CHECKS.with(|checks| checks.set(checks.get() + 1));
    let lengths = solved_closed_axes(support, stated, resolution, ctx)?;
    Ok(match lengths {
        [Some(length), None] => Some((0, length)),
        [None, Some(length)] => Some((1, length)),
        _ => None,
    })
}

fn closed_parameter_area(points: &[[f64; 2]], periods: [Option<f64>; 2]) -> Option<SignedArea> {
    let (first, last) = (*points.first()?, *points.last()?);
    let mut low = first;
    let mut high = first;
    for point in points {
        for axis in 0..2 {
            low[axis] = low[axis].min(point[axis]);
            high[axis] = high[axis].max(point[axis]);
        }
    }
    let extent = (high[0] - low[0]).hypot(high[1] - low[1]);
    if !extent.is_finite() {
        return None;
    }
    for axis in 0..2 {
        let reference = periods[axis].unwrap_or(extent);
        let gap = (last[axis] - first[axis]).abs();
        if !(gap.is_finite() && gap <= PARAMETER_RING_CLOSURE_FRACTION * reference) {
            return None;
        }
    }
    Some(SignedArea {
        twice: polygon_signed_area_twice(points),
        extent,
    })
}

fn parameter_image(
    items: &[BoundaryItem],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<[f64; 2]>>, CodecError> {
    let mut points = Vec::new();
    for item in items {
        if item.pcurves.is_empty() {
            return Ok(None);
        }
        let mut item_points = Vec::new();
        for (geometry, range) in &item.pcurves {
            for parameter in sample_parameters(*range) {
                let Some(point) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::pcurve_uv(ctx, geometry, parameter),
                )?)?
                else {
                    return Ok(None);
                };
                item_points.push([point.u, point.v]);
            }
        }
        if item.pcurves_run_backward() {
            item_points.reverse();
        }
        points.extend(item_points);
    }
    Ok(Some(points))
}

#[derive(Debug, Clone, Copy)]
struct Turn {
    axis: usize,
    forward: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Extremes {
    lowest: [f64; 2],
    highest: [f64; 2],
}

impl Extremes {
    const fn at(value: f64) -> Self {
        Self {
            lowest: [value; 2],
            highest: [value; 2],
        }
    }

    fn join(self, other: Self) -> Self {
        Self {
            lowest: [
                self.lowest[0].min(other.lowest[0]),
                self.lowest[1].min(other.lowest[1]),
            ],
            highest: [
                self.highest[0].max(other.highest[0]),
                self.highest[1].max(other.highest[1]),
            ],
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Turning {
    position: usize,
    outer: bool,
    turn: Turn,
    extremes: Extremes,
}

fn boundary_extremes(items: &[BoundaryItem], axis: usize) -> Option<Extremes> {
    let mut joined: Option<Extremes> = None;
    for (geometry, range) in items.iter().flat_map(|item| &item.pcurves) {
        let extremes = pcurve_extremes(geometry, *range, axis)?;
        joined = Some(joined.map_or(extremes, |joined| joined.join(extremes)));
    }
    joined
}

/// The extremes on `axis` of a parameter curve over `range`, from the Bézier
/// net of each knot span inside `range` (see `restricted_pcurve_spans`). A
/// Bézier span with positive weights lies in the hull of its controls and
/// passes through its end controls. A span of degree one has
/// its extremes at its ends, and a span of degree two at its ends or where
/// its derivative on `axis` is zero. A span of higher degree has each
/// extreme between its control extreme and the extreme of its points at the
/// span ends and at [`BRACKET_SPAN_SAMPLES`] steps.
fn pcurve_extremes(geometry: &PcurveGeometry, range: [f64; 2], axis: usize) -> Option<Extremes> {
    let PcurveGeometry::Nurbs { nurbs } = geometry else {
        return None;
    };
    let degree = usize::try_from(nurbs.degree()).ok()?;
    let range = [range[0].min(range[1]), range[0].max(range[1])];
    let knots = nurbs.knots();
    if bezier_blends(bezier_span_count(knots, range), degree)
        .is_none_or(|blends| blends > MAX_BEZIER_BLENDS)
    {
        return None;
    }
    let mut joined: Option<Extremes> = None;
    for span in &super::restricted_pcurve_spans(nurbs, range)? {
        let extremes = span_extremes(&span.controls, axis)?;
        joined = Some(joined.map_or(extremes, |joined| joined.join(extremes)));
    }
    joined
}

/// The extremes on `axis` of the homogeneous Bézier span `net`.
fn span_extremes(net: &[[f64; 4]], axis: usize) -> Option<Extremes> {
    let coordinate = |control: &[f64; 4]| {
        let value = control[axis] / control[3];
        (control[3].is_finite() && control[3] > 0.0 && value.is_finite()).then_some(value)
    };
    let values = net.iter().map(coordinate).collect::<Option<Vec<_>>>()?;
    let ends = Extremes::at(*values.first()?).join(Extremes::at(*values.last()?));
    let at = |parameter: f64| coordinate(&value(net, parameter)).map(Extremes::at);
    match values.len() {
        0 | 1 => None,
        2 => Some(ends),
        3 => quadratic_stationary(net, axis)
            .into_iter()
            .flatten()
            .try_fold(ends, |joined, parameter| Some(joined.join(at(parameter)?))),
        _ => {
            let attained = (1..BRACKET_SPAN_SAMPLES).try_fold(ends, |joined, step| {
                let parameter = f64::from(step) / f64::from(BRACKET_SPAN_SAMPLES);
                Some(joined.join(at(parameter)?))
            })?;
            let hull = values
                .iter()
                .fold(ends, |joined, value| joined.join(Extremes::at(*value)));
            Some(Extremes {
                lowest: [hull.lowest[0], attained.lowest[1]],
                highest: [attained.highest[0], hull.highest[1]],
            })
        }
    }
}

/// The parameters in `(0, 1)` at which the coordinate on `axis` of the
/// homogeneous quadratic Bézier span `net` is stationary: the roots of the
/// numerator `N′W − NW′` of its derivative, a quadratic in the parameter.
fn quadratic_stationary(net: &[[f64; 4]], axis: usize) -> [Option<f64>; 2] {
    let &[first, middle, last] = net else {
        return [None, None];
    };
    let power = |bernstein: [f64; 3]| {
        [
            bernstein[0],
            2.0 * (bernstein[1] - bernstein[0]),
            2.0f64.mul_add(-bernstein[1], bernstein[0]) + bernstein[2],
        ]
    };
    let weight = power([first[3], middle[3], last[3]]);
    let value = power([first[axis], middle[axis], last[axis]]);
    let constant = value[1].mul_add(weight[0], -value[0] * weight[1]);
    let linear = 2.0 * value[2].mul_add(weight[0], -value[0] * weight[2]);
    let quadratic = value[2].mul_add(weight[1], -value[1] * weight[2]);
    let roots = if quadratic == 0.0 {
        [(linear != 0.0).then(|| -constant / linear), None]
    } else {
        let discriminant = linear.mul_add(linear, -4.0 * quadratic * constant);
        if discriminant < 0.0 {
            [None, None]
        } else {
            let q = -0.5 * (linear + discriminant.sqrt().copysign(linear));
            [Some(q / quadratic), (q != 0.0).then(|| constant / q)]
        }
    };
    roots.map(|root| root.filter(|parameter| *parameter > 0.0 && *parameter < 1.0))
}

fn turn_of(points: &[[f64; 2]], axis: usize, length: f64) -> Option<Turn> {
    let (first, last) = (*points.first()?, *points.last()?);
    let other = 1 - axis;
    let mut low = first;
    let mut high = first;
    for point in points {
        for axis in 0..2 {
            low[axis] = low[axis].min(point[axis]);
            high[axis] = high[axis].max(point[axis]);
        }
    }
    let extent = (high[0] - low[0]).hypot(high[1] - low[1]);
    let gap = last[axis] - first[axis];
    let turns = (gap / length).round();
    let turned = turns.abs() == 1.0
        && (gap - turns * length).abs() <= PARAMETER_RING_CLOSURE_FRACTION * length
        && (last[other] - first[other]).abs() <= PARAMETER_RING_CLOSURE_FRACTION * extent
        && points
            .windows(2)
            .all(|pair| (pair[1][axis] - pair[0][axis]).abs() <= TURN_JUMP_FRACTION * length);
    turned.then_some(Turn {
        axis,
        forward: turns > 0.0,
    })
}

fn corner_parameters(geometry: &SolvedCurveGeometry) -> Option<Vec<f64>> {
    match geometry {
        SolvedCurveGeometry::Nurbs(nurbs) if nurbs.degree() == 1 => Some(nurbs.knots().to_vec()),
        SolvedCurveGeometry::Transformed(placed) => corner_parameters(placed.basis()),
        _ => None,
    }
}

fn nurbs_knots(geometry: &SolvedCurveGeometry) -> Option<&[f64]> {
    match geometry {
        SolvedCurveGeometry::Nurbs(nurbs) => Some(nurbs.knots()),
        SolvedCurveGeometry::Transformed(placed) => nurbs_knots(placed.basis()),
        _ => None,
    }
}

fn curved_model_parameters(geometry: &CurveGeometry, range: [f64; 2]) -> Vec<f64> {
    // resource-cap: MAX_CURVED_SAMPLES = 4
    const MAX_CURVED_SAMPLES: usize = 512;
    const TARGET_CURVED_SAMPLES: usize = 256;

    let Some(knots) = geometry.solved().and_then(nurbs_knots) else {
        return sample_parameters_with(range, CURVED_MODEL_BOUNDARY_SAMPLES).collect();
    };
    let mut breaks = vec![range[0]];
    for &knot in knots {
        if knot > range[0] && knot < range[1] && knot > *breaks.last().unwrap_or(&range[0]) {
            breaks.push(knot);
        }
    }
    breaks.push(range[1]);
    let Some(span_count) = breaks.len().checked_sub(1) else {
        return sample_parameters_with(range, CURVED_MODEL_BOUNDARY_SAMPLES).collect();
    };
    if span_count <= 1 {
        return sample_parameters_with(range, CURVED_MODEL_BOUNDARY_SAMPLES).collect();
    }
    let max_steps_per_span = usize::try_from(CURVED_MODEL_BOUNDARY_SAMPLES).unwrap_or(64);
    let steps_per_span = if span_count >= MAX_CURVED_SAMPLES {
        1_u32
    } else {
        u32::try_from((TARGET_CURVED_SAMPLES / span_count).clamp(4, max_steps_per_span))
            .unwrap_or(4)
    };
    let steps_per_span_usize = usize::try_from(steps_per_span).unwrap_or(4);
    let capacity = span_count
        .checked_mul(steps_per_span_usize)
        .map_or(MAX_CURVED_SAMPLES, |n| n.min(MAX_CURVED_SAMPLES))
        + 1;
    let mut parameters = Vec::with_capacity(capacity);
    parameters.push(range[0]);
    for pair in breaks.windows(2) {
        for step in 1..=steps_per_span {
            let t = pair[0] + (pair[1] - pair[0]) * f64::from(step) / f64::from(steps_per_span);
            parameters.push(t);
        }
        if parameters.len() >= MAX_CURVED_SAMPLES {
            if parameters.last().copied() != Some(range[1]) {
                parameters.push(range[1]);
            }
            break;
        }
    }
    parameters
}

fn model_curve_points(
    geometry: &CurveGeometry,
    range: [f64; 2],
    subdivide_lines: bool,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<Point3>>, CodecError> {
    let parameters = if subdivide_lines {
        curved_model_parameters(geometry, range)
    } else {
        match geometry.solved().and_then(corner_parameters) {
            Some(corners) => std::iter::once(range[0])
                .chain(
                    corners
                        .into_iter()
                        .filter(|corner| range[0] < *corner && *corner < range[1]),
                )
                .chain([range[1]])
                .collect(),
            None => sample_parameters(range).collect::<Vec<_>>(),
        }
    };
    let mut points = Vec::new();
    for parameter in parameters {
        let Some(point) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::curve_point(ctx, geometry, parameter),
        )?)?
        else {
            return Ok(None);
        };
        points.push(point.get());
    }
    Ok(Some(points))
}

fn model_boundary_points(
    items: &[BoundaryItem],
    index: &ModelIndex<'_>,
    subdivide_lines: bool,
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
        let Some(range) = item.source_edge.param_range() else {
            return Ok(None);
        };
        let Some(mut item_points) =
            model_curve_points(&curve.geometry, range.get(), subdivide_lines, ctx)?
        else {
            return Ok(None);
        };
        if item.sense == Sense::Reversed {
            item_points.reverse();
        }
        points.extend(item_points);
    }
    Ok(Some(points))
}

/// The diagonal of the box around `points`.
pub(super) fn points_extent(points: &[Point3]) -> Option<f64> {
    let origin = points.first().copied()?;
    let (low, high) = points.iter().fold((origin, origin), |(low, high), point| {
        (
            Point3::new(low.x.min(point.x), low.y.min(point.y), low.z.min(point.z)),
            Point3::new(
                high.x.max(point.x),
                high.y.max(point.y),
                high.z.max(point.z),
            ),
        )
    });
    Some(high.distance(low))
}

/// The signed area of the closed polygon through `points` about `normal`:
/// positive when it runs counterclockwise about it.
fn polygon_area_about(points: &[Point3], normal: Vector3) -> Option<SignedArea> {
    let origin = points.first().copied()?;
    let mut twice = 0.0;
    for (position, point) in points.iter().enumerate() {
        let next = points[(position + 1) % points.len()];
        twice += point
            .vector_from(origin)
            .cross(next.vector_from(origin))
            .dot(normal);
    }
    Some(SignedArea {
        twice,
        extent: points_extent(points)?,
    })
}

/// The winding of one closed model curve on a plane as the outer or an inner
/// boundary of a face whose oriented normal is `normal`.
pub(in crate::entities) fn closed_curve_winding(
    (geometry, range): (&CurveGeometry, [f64; 2]),
    normal: Vector3,
    outer: bool,
    ctx: &DecodeContext<'_>,
) -> Result<BoundaryWinding, CodecError> {
    let area = model_curve_points(geometry, range, false, ctx)?
        .and_then(|points| polygon_area_about(&points, normal));
    Ok(winding_from_area(area, outer))
}

/// The signed model-space area of a boundary on a plane about the plane
/// normal: positive when it runs counterclockwise about that normal.
fn planar_model_boundary_signed_area(
    items: &[BoundaryItem],
    index: &ModelIndex<'_>,
    normal: Vector3,
    ctx: &DecodeContext<'_>,
) -> Result<Option<SignedArea>, CodecError> {
    let Some(points) = model_boundary_points(items, index, false, ctx)? else {
        return Ok(None);
    };
    Ok(polygon_area_about(&points, normal))
}

pub(super) struct TrimmedSupport<'a, 'ir> {
    pub(super) index: &'a ModelIndex<'ir>,
    pub(super) surface_id: &'a SurfaceId,
    pub(super) geometry: &'a SurfaceGeometry,
    pub(super) stated: [Option<[f64; 2]>; 2],
    pub(super) resolution: f64,
    pub(super) fit_tolerance: f64,
}

struct InvertedUvImage {
    points: Vec<[f64; 2]>,
    domain_spans: [Option<f64>; 2],
}

/// The parameter length of one turn on each axis on which `support` closes.
/// An analytic periodic axis closes over its period. A NURBS axis closes
/// over its stated parameter range in `stated` where its two isocurves at
/// the ends of that range agree within `resolution`, the check that the
/// Type 128 closed flags meet.
fn solved_closed_axes(
    support: &SolvedSurfaceGeometry,
    stated: [Option<[f64; 2]>; 2],
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<[Option<f64>; 2], CodecError> {
    let SolvedSurfaceGeometry::Nurbs(nurbs) = support else {
        return Ok(support.parameter_periods());
    };
    let mut lengths = [None, None];
    for (axis, fixed_axis) in [SurfaceParameterAxis::U, SurfaceParameterAxis::V]
        .into_iter()
        .enumerate()
    {
        let (Some(fixed), Some(varying)) = (stated[axis], stated[1 - axis]) else {
            continue;
        };
        if super::super::surfaces::surface_boundary_is_closed(
            EvaluationAdmission::Decode(ctx),
            nurbs,
            fixed_axis,
            fixed,
            varying,
            resolution,
        )? == Some(true)
        {
            lengths[axis] = Some(fixed[1] - fixed[0]);
        }
    }
    Ok(lengths)
}

fn support_closed_axes(
    support: &TrimmedSupport<'_, '_>,
    ctx: &DecodeContext<'_>,
) -> Result<[Option<f64>; 2], CodecError> {
    match support.geometry.solved() {
        Some(solved) => solved_closed_axes(solved, support.stated, support.resolution, ctx),
        None => {
            let ([Some(u_bounds), Some(v_bounds)], Some(evaluator)) = (
                support.stated,
                cadmpeg_ir::eval::ModelSurfaceEvaluator::new(support.index, support.surface_id),
            ) else {
                return Ok([None, None]);
            };
            let mut lengths = [None, None];
            let axis_closed = |axis: usize| -> Result<bool, CodecError> {
                let (fixed, varying) = if axis == 0 {
                    (u_bounds, v_bounds)
                } else {
                    (v_bounds, u_bounds)
                };
                for fraction in [0.25, 0.5, 0.75] {
                    let t = varying[0] + (varying[1] - varying[0]) * fraction;
                    let (p0, p1) = if axis == 0 {
                        ((fixed[0], t), (fixed[1], t))
                    } else {
                        ((t, fixed[0]), (t, fixed[1]))
                    };
                    let Some(a) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        evaluator.point(EvaluationAdmission::Decode(ctx), p0.0, p0.1),
                    )?)?
                    else {
                        return Ok(false);
                    };
                    let Some(b) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        evaluator.point(EvaluationAdmission::Decode(ctx), p1.0, p1.1),
                    )?)?
                    else {
                        return Ok(false);
                    };
                    if a.get().distance(b.get()) > support.fit_tolerance {
                        return Ok(false);
                    }
                }
                Ok(true)
            };
            if axis_closed(0)? {
                lengths[0] = Some(u_bounds[1] - u_bounds[0]);
            }
            if axis_closed(1)? {
                lengths[1] = Some(v_bounds[1] - v_bounds[0]);
            }
            Ok(lengths)
        }
    }
}

/// The parameters of `points` on `support`, with the largest distance of a
/// point from its place there.
fn invert_model_points_on_solved(
    points: &[Point3],
    solved: &SolvedSurfaceGeometry,
    stated: [Option<[f64; 2]>; 2],
    fit_tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(InvertedUvImage, f64)>, CodecError> {
    let mut apart = 0.0_f64;
    match solved {
        SolvedSurfaceGeometry::Nurbs(nurbs) => {
            let domain_spans = [
                stated[0]
                    .or_else(|| {
                        cadmpeg_ir::eval::nurbs_domain_knots(
                            nurbs.u_degree(),
                            nurbs.u_knots(),
                            nurbs.u_count(),
                        )
                    })
                    .map(|[a, b]| (b - a).abs()),
                stated[1]
                    .or_else(|| {
                        cadmpeg_ir::eval::nurbs_domain_knots(
                            nurbs.v_degree(),
                            nurbs.v_knots(),
                            nurbs.v_count(),
                        )
                    })
                    .map(|[a, b]| (b - a).abs()),
            ];
            let mut uvs = Vec::with_capacity(points.len());
            let mut seed: Option<Point2> = None;
            for &point in points {
                let mut found = cadmpeg_ir::eval::nurbs_surface_parameter_and_point_near_point(
                    EvaluationAdmission::Decode(ctx),
                    nurbs,
                    point,
                    seed,
                )?
                .filter(|(_, evaluated)| evaluated.get().distance(point) <= fit_tolerance);
                if found.is_none() && seed.is_some() {
                    found = cadmpeg_ir::eval::nurbs_surface_parameter_and_point_near_point(
                        EvaluationAdmission::Decode(ctx),
                        nurbs,
                        point,
                        None,
                    )?
                    .filter(|(_, evaluated)| evaluated.get().distance(point) <= fit_tolerance);
                }
                let Some((parameters, evaluated)) = found else {
                    return Ok(None);
                };
                apart = apart.max(evaluated.get().distance(point));
                seed = Some(parameters.get());
                uvs.push([parameters.u, parameters.v]);
            }
            Ok(Some((
                InvertedUvImage {
                    points: uvs,
                    domain_spans,
                },
                apart,
            )))
        }
        SolvedSurfaceGeometry::Cylinder(_)
        | SolvedSurfaceGeometry::Cone(_)
        | SolvedSurfaceGeometry::Sphere(_)
        | SolvedSurfaceGeometry::Torus(_) => {
            let domain_spans = stated.map(|bounds| bounds.map(|[a, b]| (b - a).abs()));
            let mut uvs = Vec::with_capacity(points.len());
            for &point in points {
                let Some(parameters) =
                    cadmpeg_ir::eval::analytic_surface_parameters_solved(solved, point)
                else {
                    return Ok(None);
                };
                let Some(evaluated) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::surface_point_solved(
                        ctx,
                        solved,
                        parameters.u,
                        parameters.v,
                    ),
                )?)?
                else {
                    return Ok(None);
                };
                let distance = evaluated.get().distance(point);
                if distance > fit_tolerance {
                    return Ok(None);
                }
                apart = apart.max(distance);
                uvs.push([parameters.u, parameters.v]);
            }
            Ok(Some((
                InvertedUvImage {
                    points: uvs,
                    domain_spans,
                },
                apart,
            )))
        }
        _ => Ok(None),
    }
}

fn invert_model_points_on_surface(
    points: &[Point3],
    support: &TrimmedSupport<'_, '_>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<InvertedUvImage>, CodecError> {
    let fit_tolerance = support.fit_tolerance;
    let stated = support.stated;
    if !fit_tolerance.is_finite() || fit_tolerance < 0.0 || points.is_empty() {
        return Ok(None);
    }
    match support.geometry.solved() {
        Some(solved) => {
            let inverted =
                invert_model_points_on_solved(points, solved, stated, fit_tolerance, ctx)?;
            Ok(inverted.map(|(image, _)| image))
        }
        None => {
            let [Some(u_bounds), Some(v_bounds)] = stated else {
                return Ok(None);
            };
            if !(u_bounds[0].is_finite()
                && u_bounds[1].is_finite()
                && v_bounds[0].is_finite()
                && v_bounds[1].is_finite()
                && u_bounds[0] < u_bounds[1]
                && v_bounds[0] < v_bounds[1])
            {
                return Ok(None);
            }
            let Some(evaluator) =
                cadmpeg_ir::eval::ModelSurfaceEvaluator::new(support.index, support.surface_id)
            else {
                return Ok(None);
            };
            let mut grid = Vec::new();
            for ui in 0..PROCEDURAL_SEED_GRID {
                let u = u_bounds[0]
                    + (u_bounds[1] - u_bounds[0]) * (f64::from(ui) + 0.5)
                        / f64::from(PROCEDURAL_SEED_GRID);
                for vi in 0..PROCEDURAL_SEED_GRID {
                    let v = v_bounds[0]
                        + (v_bounds[1] - v_bounds[0]) * (f64::from(vi) + 0.5)
                            / f64::from(PROCEDURAL_SEED_GRID);
                    if let Some(evaluated) =
                        finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                            evaluator.point(EvaluationAdmission::Decode(ctx), u, v),
                        )?)?
                    {
                        if let (Some(fu), Some(fv)) = (FiniteReal::new(u), FiniteReal::new(v)) {
                            grid.push(([fu, fv], evaluated.get()));
                        }
                    }
                }
            }
            if grid.is_empty() {
                return Ok(None);
            }
            let search = FootSearch {
                axes: [FootAxis::between(u_bounds), FootAxis::between(v_bounds)],
                steps: PROCEDURAL_FOOT_STEPS,
                trials: PROCEDURAL_FOOT_TRIALS,
                reach: fit_tolerance * 0.1,
            };
            let solve_from = |target: Point3,
                              seed: [FiniteReal; 2]|
             -> Result<Option<[FiniteReal; 2]>, CodecError> {
                let foot = surface_foot::<CodecError>(&search, target, seed, |[u, v]| {
                    Ok(finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                        evaluator.partials(EvaluationAdmission::Decode(ctx), u.get(), v.get()),
                    )?)?
                    .map(FootJet::from))
                })?;
                Ok(foot
                    .filter(|foot| foot.distance <= fit_tolerance)
                    .map(|foot| foot.parameters))
            };
            let mut uvs = Vec::with_capacity(points.len());
            let mut previous: Option<[FiniteReal; 2]> = None;
            for &point in points {
                let mut found = match previous {
                    Some(seed) => solve_from(point, seed)?,
                    None => None,
                };
                if found.is_none() {
                    let best_seed = grid
                        .iter()
                        .min_by(|a, b| a.1.distance(point).total_cmp(&b.1.distance(point)))
                        .map(|(uv, _)| *uv);
                    if let Some(seed) = best_seed {
                        found = solve_from(point, seed)?;
                    }
                }
                let Some(parameters) = found else {
                    return Ok(None);
                };
                previous = Some(parameters);
                uvs.push([parameters[0].get(), parameters[1].get()]);
            }
            Ok(Some(InvertedUvImage {
                points: uvs,
                domain_spans: [
                    Some((u_bounds[1] - u_bounds[0]).abs()),
                    Some((v_bounds[1] - v_bounds[0]).abs()),
                ],
            }))
        }
    }
}

/// The support parameters of points along a model curve, or `None` where one
/// lies farther from the support than its fit tolerance.
pub(super) fn model_curve_on_support(
    (geometry, range): (&CurveGeometry, [f64; 2]),
    support: &TrimmedSupport<'_, '_>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<Vec<[f64; 2]>>, CodecError> {
    let Some(points) = model_curve_points(geometry, range, true, ctx)? else {
        return Ok(None);
    };
    Ok(invert_model_points_on_surface(&points, support, ctx)?.map(|image| image.points))
}

fn unwrap_recovered_uv(
    raw_uvs: Vec<[f64; 2]>,
    closed_axes: [Option<f64>; 2],
    domain_spans: [Option<f64>; 2],
) -> Option<Vec<[f64; 2]>> {
    let mut unwrapped: Vec<[f64; 2]> = Vec::with_capacity(raw_uvs.len());
    let mut offsets = [0.0_f64; 2];
    for uv in raw_uvs {
        let mut current = [uv[0] + offsets[0], uv[1] + offsets[1]];
        if let Some(previous) = unwrapped.last().copied() {
            for axis in 0..2 {
                if let Some(period) = closed_axes[axis] {
                    if period <= 0.0 || !period.is_finite() {
                        return None;
                    }
                    let delta = current[axis] - previous[axis];
                    let shift = (delta / period).round() * period;
                    offsets[axis] -= shift;
                    current[axis] -= shift;
                    if (current[axis] - previous[axis]).abs() > 0.25 * period {
                        return None;
                    }
                } else if let Some(span) = domain_spans[axis] {
                    if span > 0.0 && (current[axis] - previous[axis]).abs() > 0.5 * span {
                        return None;
                    }
                }
            }
        }
        unwrapped.push(current);
    }
    Some(unwrapped)
}

fn recovered_model_parameter_area(
    items: &[BoundaryItem],
    support: &TrimmedSupport<'_, '_>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<SignedArea>, CodecError> {
    let Some(points) = model_boundary_points(items, support.index, true, ctx)? else {
        return Ok(None);
    };
    let Some(inverted) = invert_model_points_on_surface(&points, support, ctx)? else {
        return Ok(None);
    };
    let closed_axes = support_closed_axes(support, ctx)?;
    let Some(unwrapped) = unwrap_recovered_uv(inverted.points, closed_axes, inverted.domain_spans)
    else {
        return Ok(None);
    };
    let area = closed_parameter_area(&unwrapped, closed_axes).map(|area| {
        match support.geometry.solved() {
            Some(solved) => SignedArea {
                twice: support_oriented_area(area.twice, solved),
                ..area
            },
            None => area,
        }
    });
    Ok(area)
}

/// Whether the isocurve of `support` that holds `axis` at `value` is one point
/// within `resolution`.
fn isocurve_collapses(
    support: &SolvedSurfaceGeometry,
    axis: usize,
    value: f64,
    along: [f64; 2],
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let mut first: Option<Point3> = None;
    for parameter in sample_parameters_with(along, ISOCURVE_COLLAPSE_STEPS) {
        let [u, v] = if axis == 0 {
            [value, parameter]
        } else {
            [parameter, value]
        };
        let Some(point) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::surface_point_solved(ctx, support, u, v),
        )?)?
        else {
            return Ok(false);
        };
        if first.get_or_insert(point.get()).distance(point.get()) > resolution {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether a closed loop on `support` bounds a region on one side only: a
/// region on the other side needs a boundary of its own. The end isocurves of
/// a NURBS support that closes on one axis give that boundary unless both
/// collapse to a point.
fn loop_bounds_one_region(
    support: &SolvedSurfaceGeometry,
    stated: [Option<[f64; 2]>; 2],
    closed_axes: [Option<f64>; 2],
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let closed = match (support, closed_axes) {
        (
            SolvedSurfaceGeometry::Plane(_)
            | SolvedSurfaceGeometry::Cylinder(_)
            | SolvedSurfaceGeometry::Cone(_),
            _,
        )
        | (SolvedSurfaceGeometry::Nurbs(_), [None, None]) => return Ok(true),
        (SolvedSurfaceGeometry::Nurbs(_), [Some(_), None]) => 0,
        (SolvedSurfaceGeometry::Nurbs(_), [None, Some(_)]) => 1,
        _ => return Ok(false),
    };
    let (Some(along), Some(ends)) = (stated[closed], stated[1 - closed]) else {
        return Ok(false);
    };
    for end in ends {
        if !isocurve_collapses(support, 1 - closed, end, along, resolution, ctx)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the parameter area of a loop is larger than an error of `apart`
/// millimetres in every one of its `points` can give. The area scales to model
/// space by the least area element of the support at the loop.
fn area_exceeds_distance(
    area: SignedArea,
    points: &[Point3],
    image: &[[f64; 2]],
    support: &SolvedSurfaceGeometry,
    apart: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let mut element = f64::INFINITY;
    for &[u, v] in image {
        let Some(partials) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::surface_partials_solved(
                EvaluationAdmission::Decode(ctx),
                support,
                u,
                v,
            ),
        )?)?
        else {
            return Ok(false);
        };
        element = element.min(partials.du.cross(partials.dv.get()).norm());
    }
    let perimeter: f64 = points
        .windows(2)
        .map(|pair| pair[0].distance(pair[1]))
        .sum();
    Ok(0.5 * area.twice.abs() * element > perimeter * apart)
}

/// The winding about the normal of `support` of the loop that `curves` close
/// in order, where the loop bounds a region on one side only. The curves may
/// lie apart from a curved support by [`BOUNDARY_GAP_FRACTION`] of the loop
/// size while the loop encloses more area than that distance can.
pub(in crate::entities) fn model_loop_winding(
    curves: &[(&CurveGeometry, [f64; 2], Sense)],
    outer: bool,
    support: &SolvedSurfaceGeometry,
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<BoundaryWinding, CodecError> {
    let unresolved = Ok(winding_from_area(None, outer));
    let stated = match support {
        SolvedSurfaceGeometry::Nurbs(nurbs) => [
            cadmpeg_ir::eval::nurbs_domain_knots(
                nurbs.u_degree(),
                nurbs.u_knots(),
                nurbs.u_count(),
            ),
            cadmpeg_ir::eval::nurbs_domain_knots(
                nurbs.v_degree(),
                nurbs.v_knots(),
                nurbs.v_count(),
            ),
        ],
        _ => [None, None],
    };
    let closed_axes = solved_closed_axes(support, stated, resolution, ctx)?;
    if !loop_bounds_one_region(support, stated, closed_axes, resolution, ctx)? {
        return unresolved;
    }
    let plane = match support {
        SolvedSurfaceGeometry::Plane(plane) => Some(*plane.frame().axis().as_raw()),
        _ => None,
    };
    let mut points = Vec::new();
    for (geometry, range, sense) in curves {
        let Some(mut run) = model_curve_points(geometry, *range, plane.is_none(), ctx)? else {
            return unresolved;
        };
        if *sense == Sense::Reversed {
            run.reverse();
        }
        points.extend(run);
    }
    if let Some(normal) = plane {
        return Ok(winding_from_area(
            polygon_area_about(&points, normal),
            outer,
        ));
    }
    let Some(size) = points_extent(&points) else {
        return unresolved;
    };
    let fit_tolerance = resolution.max(BOUNDARY_GAP_FRACTION * size);
    let Some((image, apart)) =
        invert_model_points_on_solved(&points, support, stated, fit_tolerance, ctx)?
    else {
        return unresolved;
    };
    let Some(uvs) = unwrap_recovered_uv(image.points, closed_axes, image.domain_spans) else {
        return unresolved;
    };
    let Some(area) = closed_parameter_area(&uvs, closed_axes) else {
        return unresolved;
    };
    if !area_exceeds_distance(area, &points, &uvs, support, apart, ctx)? {
        return unresolved;
    }
    let area = SignedArea {
        twice: support_oriented_area(area.twice, support),
        ..area
    };
    Ok(winding_from_area(Some(area), outer))
}

fn support_oriented_area(twice_area: f64, support: &SolvedSurfaceGeometry) -> f64 {
    match support {
        SolvedSurfaceGeometry::Nurbs(nurbs) if nurbs.normal_reversed() => -twice_area,
        _ => twice_area,
    }
}

/// The winding of each Type 144 boundary of one face against the neutral
/// loop direction, from its items and whether it is the outer boundary.
/// Type 144 and Type 142 state no traversal direction, and the face keeps the
/// support normal, so each boundary must keep the face on its left about that
/// normal: the outer boundary runs counterclockwise and every inner boundary
/// clockwise. Where every boundary has a parameter-space image, a boundary
/// has no closed image, the support closes on exactly one axis over its
/// `stated` parameter ranges within `resolution`, and exactly two
/// boundaries turn once around that axis, one of them the outer boundary,
/// the two bound the strip between them.
fn degenerate_pole_parameter_area(
    points: &[[f64; 2]],
    support: &TrimmedSupport<'_, '_>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<SignedArea>, CodecError> {
    const POLE_CHECK_SAMPLES: u32 = 8;

    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return Ok(None);
    };
    if points.len() < 3 {
        return Ok(None);
    }
    let mut low = first;
    let mut high = first;
    for point in points {
        for axis in 0..2 {
            low[axis] = low[axis].min(point[axis]);
            high[axis] = high[axis].max(point[axis]);
        }
    }
    let extent = (high[0] - low[0]).hypot(high[1] - low[1]);
    if !extent.is_finite() || extent <= 0.0 {
        return Ok(None);
    }
    let fixed_axis_aligned = (0..2).any(|axis| {
        let gap = (last[axis] - first[axis]).abs();
        let other_gap = (last[1 - axis] - first[1 - axis]).abs();
        gap.is_finite()
            && other_gap.is_finite()
            && gap <= PARAMETER_RING_CLOSURE_FRACTION * extent
            && other_gap > PARAMETER_RING_CLOSURE_FRACTION * extent
    });
    if !fixed_axis_aligned {
        return Ok(None);
    }
    let eval_at = |uv: [f64; 2]| -> Result<Option<Point3>, CodecError> {
        let point = match support.geometry.solved() {
            Some(solved) => finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::surface_point_solved(ctx, solved, uv[0], uv[1]),
            )?)?,
            None => {
                let Some(evaluator) =
                    cadmpeg_ir::eval::ModelSurfaceEvaluator::new(support.index, support.surface_id)
                else {
                    return Ok(None);
                };
                finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(evaluator.point(
                    EvaluationAdmission::Decode(ctx),
                    uv[0],
                    uv[1],
                ))?)?
            }
        };
        Ok(point.map(cadmpeg_ir::units::FinitePoint3::get))
    };
    let Some(anchor) = eval_at(first)? else {
        return Ok(None);
    };
    let tolerance = support.fit_tolerance;
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Ok(None);
    }
    for step in 1..=POLE_CHECK_SAMPLES {
        let fraction = f64::from(step) / f64::from(POLE_CHECK_SAMPLES);
        let uv = [
            first[0] + (last[0] - first[0]) * fraction,
            first[1] + (last[1] - first[1]) * fraction,
        ];
        let Some(point) = eval_at(uv)? else {
            return Ok(None);
        };
        if point.distance(anchor) > tolerance {
            return Ok(None);
        }
    }
    Ok(Some(SignedArea {
        twice: polygon_signed_area_twice(points),
        extent,
    }))
}

fn unwrap_periodic_parameter_image(
    points: &[[f64; 2]],
    closed_axes: [Option<f64>; 2],
) -> Option<Vec<[f64; 2]>> {
    let first = *points.first()?;
    if closed_axes.iter().all(Option::is_none) || points.len() < 2 {
        return None;
    }
    let mut low = first;
    let mut high = first;
    for point in points {
        for axis in 0..2 {
            low[axis] = low[axis].min(point[axis]);
            high[axis] = high[axis].max(point[axis]);
        }
    }
    let spans = [high[0] - low[0], high[1] - low[1]];
    if !spans.iter().all(|span| span.is_finite()) {
        return None;
    }
    let mut unwrapped: Vec<[f64; 2]> = Vec::with_capacity(points.len());
    let mut offsets = [0.0_f64; 2];
    let mut shifted = false;
    for &point in points {
        let mut current = [point[0] + offsets[0], point[1] + offsets[1]];
        if let Some(previous) = unwrapped.last().copied() {
            for axis in 0..2 {
                let Some(period) = closed_axes[axis] else {
                    continue;
                };
                if !period.is_finite() || period <= 0.0 {
                    continue;
                }
                let delta = current[axis] - previous[axis];
                let turns = (delta / period).round();
                if turns == 0.0 {
                    continue;
                }
                let residual = (delta - turns * period).abs();
                let other = 1 - axis;
                let other_gap = (current[other] - previous[other]).abs();
                let other_ref = spans[other].max(period);
                if residual <= PARAMETER_RING_CLOSURE_FRACTION * period
                    && other_gap <= PARAMETER_RING_CLOSURE_FRACTION * other_ref
                {
                    let shift = turns * period;
                    offsets[axis] -= shift;
                    current[axis] -= shift;
                    shifted = true;
                }
            }
        }
        unwrapped.push(current);
    }
    shifted.then_some(unwrapped)
}

pub(super) fn trimmed_boundary_windings<'a>(
    boundaries: impl IntoIterator<Item = (&'a [BoundaryItem], bool)>,
    support: &TrimmedSupport<'_, '_>,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<BoundaryWinding>, CodecError> {
    let solved = support.geometry.solved();
    let periods = solved.map_or([None, None], SolvedSurfaceGeometry::parameter_periods);
    let mut cached_closed_axes: Option<[Option<f64>; 2]> = None;
    let mut windings = Vec::new();
    let mut open = Vec::new();
    let mut imaged = true;
    for (items, outer) in boundaries {
        let image = parameter_image(items, ctx)?;
        let closed = image
            .as_deref()
            .and_then(|points| closed_parameter_area(points, periods));
        let closed = match closed {
            Some(area) => Some(area),
            None => match image.as_deref() {
                Some(points) => {
                    let closed_axes = match cached_closed_axes {
                        Some(axes) => axes,
                        None => {
                            let axes = support_closed_axes(support, ctx)?;
                            cached_closed_axes = Some(axes);
                            axes
                        }
                    };
                    if let Some(unwrapped) = unwrap_periodic_parameter_image(points, closed_axes) {
                        match closed_parameter_area(&unwrapped, periods) {
                            Some(area) => Some(area),
                            None => degenerate_pole_parameter_area(&unwrapped, support, ctx)?,
                        }
                    } else {
                        degenerate_pole_parameter_area(points, support, ctx)?
                    }
                }
                None => None,
            },
        };
        let area = match (closed, solved) {
            (Some(area), Some(solved)) => Some(SignedArea {
                twice: support_oriented_area(area.twice, solved),
                ..area
            }),
            (Some(area), None) => Some(area),
            (None, Some(SolvedSurfaceGeometry::Plane(plane))) => planar_model_boundary_signed_area(
                items,
                support.index,
                *plane.frame().axis().as_raw(),
                ctx,
            )?,
            (None, _) if image.is_none() => recovered_model_parameter_area(items, support, ctx)?,
            (None, _) => None,
        };
        imaged &= image.is_some() || area.is_some();
        if let (None, Some(points)) = (area, image) {
            open.push((windings.len(), outer, items, points));
        }
        windings.push(winding_from_area(area, outer));
    }
    if !imaged || open.len() < 2 || !open.iter().any(|(_, outer, _, _)| *outer) {
        return Ok(windings);
    }
    let turn_axis = match solved {
        Some(solved) => support_turn(solved, support.stated, support.resolution, ctx)?,
        None => match support_closed_axes(support, ctx)? {
            [Some(length), None] => Some((0, length)),
            [None, Some(length)] => Some((1, length)),
            _ => None,
        },
    };
    let Some((axis, length)) = turn_axis else {
        return Ok(windings);
    };
    let mut turns = Vec::new();
    for (position, outer, items, points) in open {
        let Some(turn) = turn_of(&points, axis, length) else {
            continue;
        };
        let Some(extremes) = boundary_extremes(items, 1 - axis) else {
            return Ok(windings);
        };
        turns.push(Turning {
            position,
            outer,
            turn,
            extremes,
        });
    }
    let normal_reversed = solved.is_some_and(|solved| support_oriented_area(1.0, solved) < 0.0);
    for (position, winding) in strip_windings(&turns, normal_reversed) {
        windings[position] = winding;
    }
    Ok(windings)
}

/// The winding of each of two boundaries in `turns`, one of them the outer
/// boundary, which keeps the strip between them on the left of each about
/// the support normal. Of two disjoint boundaries that turn around the
/// closed axis, the lower one has both the lower lowest point and the lower
/// highest point on the other axis. One boundary is lower where both its
/// extreme intervals lie below those of the other by more than
/// [`RING_ORDER_TIE_FRACTION`] of their joint extent. Otherwise the
/// boundaries have no winding. The left of an advance along `u` lies toward greater
/// `v`, and the left of an advance along `v` toward smaller `u`; a support
/// normal opposite `Pu × Pv` exchanges the two sides.
fn strip_windings(turns: &[Turning], normal_reversed: bool) -> Vec<(usize, BoundaryWinding)> {
    let [a, b] = turns else {
        return Vec::new();
    };
    if !(a.outer || b.outer) {
        return Vec::new();
    }
    let tie = RING_ORDER_TIE_FRACTION
        * (a.extremes.highest[1].max(b.extremes.highest[1])
            - a.extremes.lowest[0].min(b.extremes.lowest[0]));
    let below = |first: &Extremes, second: &Extremes| {
        first.lowest[1] + tie < second.lowest[0] && first.highest[1] + tie < second.highest[0]
    };
    let [lower, upper] = if below(&a.extremes, &b.extremes) {
        [a, b]
    } else if below(&b.extremes, &a.extremes) {
        [b, a]
    } else {
        return Vec::new();
    };
    [(lower, true), (upper, false)]
        .into_iter()
        .map(|(&Turning { position, turn, .. }, strip_above)| {
            let left_above = (turn.forward == (turn.axis == 0)) != normal_reversed;
            let winding = if left_above == strip_above {
                BoundaryWinding::Kept
            } else {
                BoundaryWinding::Reversed
            };
            (position, winding)
        })
        .collect()
}

/// The winding a signed area gives an outer or inner boundary.
fn winding_from_area(area: Option<SignedArea>, outer: bool) -> BoundaryWinding {
    let Some(area) = area else {
        return BoundaryWinding::Unresolved(
            "it has no closed parameter-space image and no planar model-space image",
        );
    };
    if area.degenerate() {
        return BoundaryWinding::Unresolved("it encloses no area at the sampling resolution");
    }
    let backward = if outer {
        area.twice < 0.0
    } else {
        area.twice > 0.0
    };
    if backward {
        BoundaryWinding::Reversed
    } else {
        BoundaryWinding::Kept
    }
}

#[cfg(test)]
mod tests;
