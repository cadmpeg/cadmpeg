// SPDX-License-Identifier: Apache-2.0
//! Traversal direction of a face boundary about its support normal.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::eval::foot::{nearest_starts, surface_foot, FootAxis, FootJet, FootSearch};
use cadmpeg_ir::eval::swept::offset_base;
use cadmpeg_ir::geometry::nurbs::bezier::value;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, SurfaceParameterAxis};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::periods::band_above;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::period::whole_periods;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::polynomial::{quadratic_roots, Coefficient};
use cadmpeg_ir::scalar::{power_of_two_bound, scale_power_of_two, FiniteReal};
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::transform::Transform;

use super::{knot_domains, BoundaryItem, BOUNDARY_GAP_FRACTION};
use cadmpeg_ir::geometry::nurbs::bezier::{bezier_blends, bezier_span_count, MAX_BEZIER_BLENDS};

const BOUNDARY_WINDING_SAMPLES: u32 = 64;

const CURVED_MODEL_BOUNDARY_SAMPLES: u32 = 32;

const PROCEDURAL_SEED_GRID: u32 = 5;

const PROCEDURAL_FOOT_STEPS: usize = 24;

const PROCEDURAL_FOOT_TRIALS: usize = 8;

const PROCEDURAL_FOOT_STARTS: usize = 4;

const PARAMETER_RING_CLOSURE_FRACTION: f64 = 1.0e-2;

const BOUNDARY_AREA_DEGENERATE_FRACTION: f64 = 1.0e-9;

const RING_ORDER_TIE_FRACTION: f64 = 1.0e-9;

/// Minimum Gram determinant ratio for treating a clamped NURBS patch as an
/// invertible affine plane.
const AFFINE_GRAM_CONDITION_MIN: f64 = 1.0e-12;

/// Maximum pole departure (as a fraction of patch extent) from Greville linear
/// precision for an exact affine planar NURBS surface.
const AFFINE_POLE_TOLERANCE_FRACTION: f64 = 1.0e-12;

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
    cadmpeg_ir::numeric::planar::polygon_area_twice(points)
        .map_or(f64::NAN, cadmpeg_ir::scalar::FiniteReal::get)
}

/// The length of the interval that `points` cover on each axis.
fn spans(points: &[[f64; 2]]) -> [f64; 2] {
    [0, 1].map(|axis| {
        let values = || points.iter().map(|point| point[axis]);
        values().fold(f64::NEG_INFINITY, f64::max) - values().fold(f64::INFINITY, f64::min)
    })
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
    let [width, height] = spans(points);
    let extent = width.hypot(height);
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
            let parameters = match geometry {
                PcurveGeometry::Nurbs { nurbs } => {
                    nurbs_span_parameters(nurbs.knots(), *range, BOUNDARY_WINDING_SAMPLES)
                }
                _ => sample_parameters(*range).collect(),
            };
            for parameter in parameters {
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
    // A common factor of the homogeneous coordinates states the same curve. A
    // factor near one keeps the products below in range.
    let largest = net
        .iter()
        .flatten()
        .fold(0.0_f64, |largest, value| largest.max(value.abs()));
    let Some(exponent) = power_of_two_bound(largest).and_then(i32::checked_neg) else {
        return [None, None];
    };
    let power = |lane: usize| {
        let [start, control, end] = [first[lane], middle[lane], last[lane]]
            .map(|value| scale_power_of_two(value, exponent).map(FiniteReal::get));
        let (start, control, end) = (start?, control?, end?);
        Some([
            start,
            2.0 * (control - start),
            2.0f64.mul_add(-control, start) + end,
        ])
    };
    let (Some(weight), Some(value)) = (power(3), power(axis)) else {
        return [None, None];
    };
    let constant = value[1].mul_add(weight[0], -value[0] * weight[1]);
    let linear = 2.0 * value[2].mul_add(weight[0], -value[0] * weight[2]);
    let quadratic = value[2].mul_add(weight[1], -value[1] * weight[2]);
    let [quadratic, linear, constant] = [quadratic, linear, constant].map(Coefficient::single);
    let mut roots = quadratic_roots(quadratic, linear, constant)
        .into_iter()
        .filter(|parameter| *parameter > 0.0 && *parameter < 1.0);
    [roots.next(), roots.next()]
}

fn turn_of(points: &[[f64; 2]], axis: usize, length: f64) -> Option<Turn> {
    let (first, last) = (*points.first()?, *points.last()?);
    let other = 1_usize.checked_sub(axis)?;
    let [width, height] = spans(points);
    let extent = width.hypot(height);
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

/// The spline under every placement of `geometry`.
pub(super) fn underlying_nurbs(geometry: &SolvedCurveGeometry) -> Option<&NurbsCurve> {
    match geometry.unplaced() {
        SolvedCurveGeometry::Nurbs(nurbs) => Some(nurbs),
        _ => None,
    }
}

fn nurbs_span_parameters(knots: &[f64], range: [f64; 2], default_steps: u32) -> Vec<f64> {
    // resource-cap: MAX_CURVED_SAMPLES = 4
    const MAX_CURVED_SAMPLES: usize = 512;
    const TARGET_CURVED_SAMPLES: usize = 256;

    let mut breaks = vec![range[0]];
    for &knot in knots {
        if knot > range[0] && knot < range[1] && knot > *breaks.last().unwrap_or(&range[0]) {
            breaks.push(knot);
        }
    }
    breaks.push(range[1]);
    let Some(span_count) = breaks.len().checked_sub(1) else {
        return sample_parameters_with(range, default_steps).collect();
    };
    if span_count <= 1 {
        return sample_parameters_with(range, default_steps).collect();
    }
    if span_count >= MAX_CURVED_SAMPLES {
        let last = span_count;
        return (0..=MAX_CURVED_SAMPLES)
            .map(|step| {
                let idx = step
                    .checked_mul(last)
                    .map_or(last, |product| product / MAX_CURVED_SAMPLES);
                breaks[idx]
            })
            .collect();
    }
    let max_steps_per_span = usize::try_from(default_steps).unwrap_or(64);
    let steps_per_span = u32::try_from(
        TARGET_CURVED_SAMPLES
            .checked_div(span_count)
            .map_or(1_usize, |steps| steps.clamp(1, max_steps_per_span)),
    )
    .unwrap_or(1);
    let mut parameters = Vec::new();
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

fn curved_model_parameters(geometry: &CurveGeometry, range: [f64; 2]) -> Vec<f64> {
    let Some(knots) = geometry
        .solved()
        .and_then(underlying_nurbs)
        .map(|curve| curve.knots())
    else {
        return sample_parameters_with(range, CURVED_MODEL_BOUNDARY_SAMPLES).collect();
    };
    nurbs_span_parameters(knots, range, CURVED_MODEL_BOUNDARY_SAMPLES)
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
        let corners = geometry
            .solved()
            .and_then(underlying_nurbs)
            .filter(|nurbs| nurbs.degree() == 1)
            .map(|nurbs| nurbs.knots().to_vec());
        match corners {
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
    let next_points = points.iter().skip(1).chain(std::iter::once(&origin));
    let mut twice = 0.0;
    for (point, next) in points.iter().zip(next_points) {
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

type CachedPartials = Vec<Option<[cadmpeg_ir::scalar::FiniteVector3; 2]>>;

struct InvertedUvImage {
    points: Vec<[f64; 2]>,
    raw_points: Option<Vec<[f64; 2]>>,
    partials: Option<CachedPartials>,
    domain_spans: [Option<f64>; 2],
}

/// Exact affine planar parameterization `S(u, v) = origin + du * u + dv * v`
/// proved directly from a non-periodic clamped B-spline surface's Greville
/// abscissae when all poles match linear precision and weights are constant.
struct AffineNurbsPlane {
    origin: Point3,
    du: Vector3,
    dv: Vector3,
    u_bounds: [f64; 2],
    v_bounds: [f64; 2],
    aa: f64,
    ab: f64,
    bb: f64,
    inv_det: f64,
    area_element: f64,
}

impl AffineNurbsPlane {
    fn try_from(nurbs: &cadmpeg_ir::geometry::nurbs::NurbsSurface) -> Option<Self> {
        if nurbs.u_periodic() || nurbs.v_periodic() {
            return None;
        }
        let u_deg = usize::try_from(nurbs.u_degree()).ok()?;
        let v_deg = usize::try_from(nurbs.v_degree()).ok()?;
        let u_count = nurbs.u_count();
        let v_count = nurbs.v_count();
        if u_deg == 0 || v_deg == 0 || u_count < 2 || v_count < 2 {
            return None;
        }
        let uk = nurbs.u_knots().as_slice();
        let vk = nurbs.v_knots().as_slice();
        if uk.len() != u_count.checked_add(u_deg)?.checked_add(1)?
            || vk.len() != v_count.checked_add(v_deg)?.checked_add(1)?
        {
            return None;
        }
        let u0 = uk[u_deg];
        let u1 = uk[u_count];
        let v0 = vk[v_deg];
        let v1 = vk[v_count];
        if !(u0.is_finite()
            && u1.is_finite()
            && v0.is_finite()
            && v1.is_finite()
            && u0 < u1
            && v0 < v1)
        {
            return None;
        }
        if !uk[..=u_deg].iter().all(|&k| k == u0)
            || !uk[u_count..].iter().all(|&k| k == u1)
            || !vk[..=v_deg].iter().all(|&k| k == v0)
            || !vk[v_count..].iter().all(|&k| k == v1)
        {
            return None;
        }
        let first_weight = nurbs.weight(0, 0).map(cadmpeg_ir::scalar::NonZeroReal::get);
        if let Some(w0) = first_weight {
            if !w0.is_finite() || w0 <= 0.0 {
                return None;
            }
            for i in 0..u_count {
                for j in 0..v_count {
                    if nurbs.weight(i, j).map(cadmpeg_ir::scalar::NonZeroReal::get) != Some(w0) {
                        return None;
                    }
                }
            }
        }
        let p00 = nurbs.pole(0, 0)?.get();
        let p10 = nurbs.pole(u_count.checked_sub(1)?, 0)?.get();
        let p01 = nurbs.pole(0, v_count.checked_sub(1)?)?.get();
        let u_span = u1 - u0;
        let v_span = v1 - v0;
        if !(u_span.is_finite() && v_span.is_finite() && u_span > 0.0 && v_span > 0.0) {
            return None;
        }
        let du = p10.vector_from(p00).scale(1.0 / u_span);
        let dv = p01.vector_from(p00).scale(1.0 / v_span);
        let origin = p00;
        let aa = du.dot(du);
        let ab = du.dot(dv);
        let bb = dv.dot(dv);
        let det = aa * bb - ab * ab;
        let inv_det = 1.0 / det;
        let area_element = du.cross(dv).norm();
        let extent = p10.distance(p00).max(p01.distance(p00));
        if !(du.x.is_finite()
            && du.y.is_finite()
            && du.z.is_finite()
            && dv.x.is_finite()
            && dv.y.is_finite()
            && dv.z.is_finite()
            && aa.is_finite()
            && ab.is_finite()
            && bb.is_finite()
            && det.is_finite()
            && inv_det.is_finite()
            && inv_det > 0.0
            && aa > 0.0
            && bb > 0.0
            && det > AFFINE_GRAM_CONDITION_MIN * aa * bb
            && area_element.is_finite()
            && area_element > 0.0
            && extent.is_finite()
            && extent > 0.0)
        {
            return None;
        }
        let u_deg_f = f64::from(nurbs.u_degree());
        let v_deg_f = f64::from(nurbs.v_degree());
        let mut du_grev = Vec::new();
        du_grev.try_reserve_exact(u_count).ok()?;
        for i in 0..u_count {
            let start = i.checked_add(1)?;
            let end = i.checked_add(u_deg)?;
            let sum: f64 = uk.get(start..=end)?.iter().map(|&k| k - u0).sum();
            let offset = sum / u_deg_f;
            if !offset.is_finite() {
                return None;
            }
            du_grev.push(offset);
        }
        let mut dv_grev = Vec::new();
        dv_grev.try_reserve_exact(v_count).ok()?;
        for j in 0..v_count {
            let start = j.checked_add(1)?;
            let end = j.checked_add(v_deg)?;
            let sum: f64 = vk.get(start..=end)?.iter().map(|&k| k - v0).sum();
            let offset = sum / v_deg_f;
            if !offset.is_finite() {
                return None;
            }
            dv_grev.push(offset);
        }
        let eps = AFFINE_POLE_TOLERANCE_FRACTION * extent;
        for (i, &gu) in du_grev.iter().enumerate() {
            for (j, &gv) in dv_grev.iter().enumerate() {
                let pole = nurbs.pole(i, j)?.get();
                let expected = Point3::new(
                    origin.x + du.x * gu + dv.x * gv,
                    origin.y + du.y * gu + dv.y * gv,
                    origin.z + du.z * gu + dv.z * gv,
                );
                if !matches!(
                    pole.distance(expected).partial_cmp(&eps),
                    Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
                ) {
                    return None;
                }
            }
        }
        Some(Self {
            origin,
            du,
            dv,
            u_bounds: [u0, u1],
            v_bounds: [v0, v1],
            aa,
            ab,
            bb,
            inv_det,
            area_element,
        })
    }

    #[inline]
    fn eval_offset(&self, s: f64, t: f64) -> Point3 {
        Point3::new(
            self.origin.x + self.du.x * s + self.dv.x * t,
            self.origin.y + self.du.y * s + self.dv.y * t,
            self.origin.z + self.du.z * s + self.dv.z * t,
        )
    }

    #[cfg(test)]
    #[inline]
    fn eval(&self, u: f64, v: f64) -> Point3 {
        self.eval_offset(u - self.u_bounds[0], v - self.v_bounds[0])
    }

    #[inline]
    fn foot(&self, point: Point3) -> ([f64; 2], f64) {
        let [u0, u1] = self.u_bounds;
        let [v0, v1] = self.v_bounds;
        let u_span = u1 - u0;
        let v_span = v1 - v0;
        let r = point.vector_from(self.origin);
        let ru = r.dot(self.du);
        let rv = r.dot(self.dv);
        let s_unc = (self.bb * ru - self.ab * rv) * self.inv_det;
        let t_unc = (self.aa * rv - self.ab * ru) * self.inv_det;
        if 0.0 <= s_unc && s_unc <= u_span && 0.0 <= t_unc && t_unc <= v_span {
            return (
                [u0 + s_unc, v0 + t_unc],
                self.eval_offset(s_unc, t_unc).distance(point),
            );
        }
        let candidates = [
            [0.0, (rv / self.bb).clamp(0.0, v_span)],
            [
                u_span,
                ((rv - self.ab * u_span) / self.bb).clamp(0.0, v_span),
            ],
            [(ru / self.aa).clamp(0.0, u_span), 0.0],
            [
                ((ru - self.ab * v_span) / self.aa).clamp(0.0, u_span),
                v_span,
            ],
        ];
        let mut best_st = candidates[0];
        let mut best_dist = self.eval_offset(best_st[0], best_st[1]).distance(point);
        for st in &candidates[1..] {
            let d = self.eval_offset(st[0], st[1]).distance(point);
            if d < best_dist {
                best_dist = d;
                best_st = *st;
            }
        }
        ([u0 + best_st[0], v0 + best_st[1]], best_dist)
    }

    #[inline]
    fn is_open_at_resolution(&self, resolution: f64) -> bool {
        let u_len = self.du.scale(self.u_bounds[1] - self.u_bounds[0]).norm();
        let v_len = self.dv.scale(self.v_bounds[1] - self.v_bounds[0]).norm();
        u_len > resolution && v_len > resolution
    }
}

#[inline]
fn same_point_bits(a: Point3, b: Point3) -> bool {
    a.x.to_bits() == b.x.to_bits()
        && a.y.to_bits() == b.y.to_bits()
        && a.z.to_bits() == b.z.to_bits()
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
    let SolvedSurfaceGeometry::Nurbs(nurbs) = support.unplaced() else {
        return Ok(support.parameter_periods());
    };
    let mut lengths = [None, None];
    for (axis, other_axis, fixed_axis) in [
        (0, 1, SurfaceParameterAxis::U),
        (1, 0, SurfaceParameterAxis::V),
    ] {
        let (Some(fixed), Some(varying)) = (stated[axis], stated[other_axis]) else {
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

/// The solved surface under the offsets that make `support`, where `support`
/// is an offset and the surface at the bottom is solved.
fn offset_base_solved<'a>(support: &TrimmedSupport<'a, '_>) -> Option<&'a SolvedSurfaceGeometry> {
    let (base, _) = offset_base(support.index, support.surface_id)?;
    (base.id != *support.surface_id)
        .then(|| base.geometry.solved())
        .flatten()
}

fn support_closed_axes(
    support: &TrimmedSupport<'_, '_>,
    ctx: &DecodeContext<'_>,
) -> Result<[Option<f64>; 2], CodecError> {
    let Some(solved) = support.geometry.solved() else {
        let [Some(u_bounds), Some(v_bounds)] = support.stated else {
            return Ok([None, None]);
        };
        // Samples cannot show that two sides meet. An offset of a solved
        // surface closes only where that surface closes and where the offset
        // sides meet all along.
        let base = offset_base_solved(support);
        let proven = match base {
            Some(base) => Some(solved_closed_axes(
                base,
                support.stated,
                support.resolution,
                ctx,
            )?),
            None => None,
        };
        let mut lengths = [None, None];
        for (axis, other_axis, fixed, varying) in
            [(0, 1, u_bounds, v_bounds), (1, 0, v_bounds, u_bounds)]
        {
            let stations = match (base, proven) {
                (Some(base), Some(proven)) => {
                    if proven[axis].is_none() {
                        continue;
                    }
                    let Some(stations) = side_stations(base, other_axis, varying) else {
                        continue;
                    };
                    stations
                }
                _ => Vec::new(),
            };
            let stations = if stations.is_empty() {
                [0.25, 0.5, 0.75]
                    .map(|fraction| varying[0] + (varying[1] - varying[0]) * fraction)
                    .to_vec()
            } else {
                stations
            };
            let mut closed = true;
            for t in stations {
                let at = |value| {
                    let uv = if axis == 0 { [value, t] } else { [t, value] };
                    eval_support_point(support, uv, ctx)
                };
                let (Some(a), Some(b)) = (at(fixed[0])?, at(fixed[1])?) else {
                    closed = false;
                    break;
                };
                if a.distance(b) > support.fit_tolerance {
                    closed = false;
                    break;
                }
            }
            if closed {
                lengths[axis] = Some(fixed[1] - fixed[0]);
            }
        }
        return Ok(lengths);
    };
    solved_closed_axes(solved, support.stated, support.resolution, ctx)
}

/// The parameters along `axis` at which two sides of an offset of `base` that
/// meet in position must meet, for them to meet everywhere. On each knot span
/// of degree `p` the sides have one normal where the product of their two
/// derivatives across the seam and the derivative along it vanishes, a
/// numerator of degree at most `6p`, so `6p + 1` places settle it. An analytic
/// base has one normal on a closed axis and names no place.
fn side_stations(base: &SolvedSurfaceGeometry, axis: usize, range: [f64; 2]) -> Option<Vec<f64>> {
    let SolvedSurfaceGeometry::Nurbs(nurbs) = base.unplaced() else {
        return Some(Vec::new());
    };
    let (knots, degree) = if axis == 0 {
        (nurbs.u_knots(), nurbs.u_degree())
    } else {
        (nurbs.v_knots(), nurbs.v_degree())
    };
    let places = degree
        .checked_mul(6)
        .and_then(|places| places.checked_add(1))?;
    let mut stations = Vec::new();
    for span in knots.as_slice().windows(2) {
        let (low, high) = (span[0].max(range[0]), span[1].min(range[1]));
        if low < high {
            stations.extend(
                (0..=places).map(|place| low + (high - low) * f64::from(place) / f64::from(places)),
            );
        }
    }
    Some(stations)
}

/// Candidate interior seed slightly off the ends of the non-periodic axis of a
/// NURBS surface periodic along the cross axis. A coarse-grid seed near a
/// collapsed pole can land directly on the pole where the periodic partial
/// vanishes and the remaining partial can be orthogonal to the target meridian;
/// retrying from the closest point on a small interior ring enters the smooth
/// basin while keeping the caller's exact `fit_tolerance` check.
fn pole_ring_retry_seed(
    ctx: &DecodeContext<'_>,
    nurbs: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    point: Point3,
    domains: [Option<[f64; 2]>; 2],
) -> Result<Option<Point2>, CodecError> {
    const POLE_SEED_OFFSET_FRACTION: f64 = 0.02;
    const POLE_RING_SAMPLES: u32 = 8;

    let periodic = [nurbs.u_periodic(), nurbs.v_periodic()];
    let mut best: Option<(f64, Point2)> = None;
    for (q_axis, p_axis) in [(0, 1), (1, 0)] {
        if !periodic[p_axis] {
            continue;
        }
        let (Some([q0, q1]), Some([p0, p1])) = (domains[q_axis], domains[p_axis]) else {
            continue;
        };
        let q_span = q1 - q0;
        let p_span = p1 - p0;
        if !(q_span.is_finite() && p_span.is_finite() && q_span > 0.0 && p_span > 0.0) {
            continue;
        }
        let offset = POLE_SEED_OFFSET_FRACTION * q_span;
        for q_seed in [q0 + offset, q1 - offset] {
            for step in 0..POLE_RING_SAMPLES {
                let p_seed = p0 + p_span * f64::from(step) / f64::from(POLE_RING_SAMPLES);
                let mut uv = [0.0; 2];
                uv[q_axis] = q_seed;
                uv[p_axis] = p_seed;
                let Some(evaluated) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::nurbs_surface_point(ctx, nurbs, uv[0], uv[1]),
                )?)?
                else {
                    continue;
                };
                let distance = evaluated.get().distance(point);
                if distance.is_finite() && best.is_none_or(|(best_dist, _)| distance < best_dist) {
                    best = Some((distance, Point2::new(uv[0], uv[1])));
                }
            }
        }
    }
    Ok(best.map(|(_, uv)| uv))
}

/// The parameters of `points` on `support`, with the largest distance of a
/// point from its place there.
fn invert_model_points_on_solved(
    points: &[Point3],
    solved: &SolvedSurfaceGeometry,
    stated: [Option<[f64; 2]>; 2],
    fit_tolerance: f64,
    affine_nurbs: Option<&AffineNurbsPlane>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(InvertedUvImage, f64)>, CodecError> {
    let mut apart = 0.0_f64;
    match solved {
        SolvedSurfaceGeometry::Nurbs(nurbs) => {
            if let Some(affine) = affine_nurbs {
                if let Some(limit) = ctx.resource_refusal() {
                    return Err(limit.into());
                }
                let domain_spans = [
                    Some(affine.u_bounds[1] - affine.u_bounds[0])
                        .filter(|span| *span > 0.0)
                        .or_else(|| stated[0].map(|[a, b]| (b - a).abs())),
                    Some(affine.v_bounds[1] - affine.v_bounds[0])
                        .filter(|span| *span > 0.0)
                        .or_else(|| stated[1].map(|[a, b]| (b - a).abs())),
                ];
                let mut uvs = Vec::new();
                if uvs.try_reserve_exact(points.len()).is_err() {
                    return Ok(None);
                }
                for &point in points {
                    if !point.is_finite() {
                        return Ok(None);
                    }
                    let (uv, distance) = affine.foot(point);
                    if !matches!(
                        distance.partial_cmp(&fit_tolerance),
                        Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
                    ) {
                        return Ok(None);
                    }
                    apart = apart.max(distance);
                    uvs.push(uv);
                }
                return Ok(Some((
                    InvertedUvImage {
                        points: uvs,
                        raw_points: None,
                        partials: None,
                        domain_spans,
                    },
                    apart,
                )));
            }
            let knots = knot_domains(nurbs);
            let domains = [knots[0].or(stated[0]), knots[1].or(stated[1])];
            let domain_spans = domains.map(|domain| domain.map(|[a, b]| (b - a).abs()));
            let mut uvs = Vec::new();
            let mut partials = Vec::new();
            if uvs.try_reserve_exact(points.len()).is_err()
                || partials.try_reserve_exact(points.len()).is_err()
            {
                return Ok(None);
            }
            let mut cache = cadmpeg_ir::eval::NurbsSurfaceNearPointCache::new(nurbs);
            let mut prev_point: Option<Point3> = None;
            let mut prev_uv: Option<Point2> = None;
            let mut prev_partials: Option<[cadmpeg_ir::scalar::FiniteVector3; 2]> = None;
            let mut prev_delta: Option<[f64; 2]> = None;
            let mut prev_dist: f64 = 0.0;
            for &point in points {
                if let (Some(last_pt), Some(last_uv)) = (prev_point, prev_uv) {
                    if same_point_bits(point, last_pt) {
                        apart = apart.max(prev_dist);
                        uvs.push([last_uv.u, last_uv.v]);
                        partials.push(prev_partials);
                        prev_delta = None;
                        continue;
                    }
                }
                let predicted = match (prev_uv, prev_delta) {
                    (Some(last), Some([du, dv])) => {
                        let small_u = domain_spans[0].is_none_or(|span| du.abs() <= 0.1 * span);
                        let small_v = domain_spans[1].is_none_or(|span| dv.abs() <= 0.1 * span);
                        (small_u && small_v).then_some(Point2::new(last.u + du, last.v + dv))
                    }
                    _ => None,
                };
                let seed = predicted.or(prev_uv);
                let mut found =
                    cadmpeg_ir::eval::nurbs_surface_parameter_and_partials_near_point_cached(
                        EvaluationAdmission::Decode(ctx),
                        &mut cache,
                        point,
                        seed,
                    )?
                    .filter(|(_, evaluated, _)| evaluated.get().distance(point) <= fit_tolerance);
                if found.is_none() && predicted.is_some() && prev_uv.is_some() {
                    found =
                        cadmpeg_ir::eval::nurbs_surface_parameter_and_partials_near_point_cached(
                            EvaluationAdmission::Decode(ctx),
                            &mut cache,
                            point,
                            prev_uv,
                        )?
                        .filter(|(_, evaluated, _)| {
                            evaluated.get().distance(point) <= fit_tolerance
                        });
                }
                if found.is_none() && seed.is_some() {
                    found =
                        cadmpeg_ir::eval::nurbs_surface_parameter_and_partials_near_point_cached(
                            EvaluationAdmission::Decode(ctx),
                            &mut cache,
                            point,
                            None,
                        )?
                        .filter(|(_, evaluated, _)| {
                            evaluated.get().distance(point) <= fit_tolerance
                        });
                }
                if found.is_none() {
                    if let Some(retry_seed) = pole_ring_retry_seed(ctx, nurbs, point, domains)? {
                        found =
                            cadmpeg_ir::eval::nurbs_surface_parameter_and_partials_near_point_cached(
                                EvaluationAdmission::Decode(ctx),
                                &mut cache,
                                point,
                                Some(retry_seed),
                            )?
                            .filter(|(_, evaluated, _)| {
                                evaluated.get().distance(point) <= fit_tolerance
                            });
                    }
                }
                let Some((parameters, evaluated, foot_partials)) = found else {
                    return Ok(None);
                };
                let dist = evaluated.get().distance(point);
                apart = apart.max(dist);
                let next_uv = parameters.get();
                prev_delta = prev_uv.map(|last| [next_uv.u - last.u, next_uv.v - last.v]);
                prev_point = Some(point);
                prev_uv = Some(next_uv);
                prev_partials = foot_partials;
                prev_dist = dist;
                uvs.push([parameters.u, parameters.v]);
                partials.push(foot_partials);
            }
            let raw_points = uvs.clone();
            Ok(Some((
                InvertedUvImage {
                    points: uvs,
                    raw_points: Some(raw_points),
                    partials: Some(partials),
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
            let mut uvs = Vec::new();
            if uvs.try_reserve_exact(points.len()).is_err() {
                return Ok(None);
            }
            for &point in points {
                let Some(parameters) =
                    cadmpeg_ir::eval::analytic_surface_parameters_solved(solved, point)
                else {
                    return Ok(None);
                };
                let Some(evaluated) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                    cadmpeg_ir::eval::decode::surface_point(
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
                    raw_points: None,
                    partials: None,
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
            // A placed support keeps the parameters of its carrier, so the
            // points are inverted under its placements.
            let (solved, placements) = solved.unplaced_with_placements();
            let Some(points) = under_placements(points, &placements) else {
                return Ok(None);
            };
            let affine = match solved {
                SolvedSurfaceGeometry::Nurbs(nurbs) => AffineNurbsPlane::try_from(nurbs),
                _ => None,
            };
            let inverted = invert_model_points_on_solved(
                &points,
                solved,
                stated,
                fit_tolerance,
                affine.as_ref(),
                ctx,
            )?;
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
                let foot = surface_foot(&search, target, seed, |[u, v], _| {
                    Ok::<_, CodecError>(
                        finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                            evaluator.partials(EvaluationAdmission::Decode(ctx), u.get(), v.get()),
                        )?)?
                        .map(FootJet::from),
                    )
                })?;
                Ok(foot
                    .filter(|foot| foot.distance <= fit_tolerance)
                    .map(|foot| foot.parameters))
            };
            let mut uvs = Vec::new();
            if uvs.try_reserve_exact(points.len()).is_err() {
                return Ok(None);
            }
            let mut previous: Option<[FiniteReal; 2]> = None;
            for &point in points {
                let mut found = match previous {
                    Some(seed) => solve_from(point, seed)?,
                    None => None,
                };
                if found.is_none() {
                    let starts = grid.iter().map(|(uv, place)| (place.distance(point), *uv));
                    for start in nearest_starts(starts, PROCEDURAL_FOOT_STARTS) {
                        found = solve_from(point, start)?;
                        if found.is_some() {
                            break;
                        }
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
                raw_points: None,
                partials: None,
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
    let mut unwrapped: Vec<[f64; 2]> = Vec::new();
    unwrapped.try_reserve_exact(raw_uvs.len()).ok()?;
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
                    let shift = whole_periods(delta, period);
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

fn support_axis_bounds(support: &TrimmedSupport<'_, '_>, axis: usize) -> Option<[f64; 2]> {
    match support
        .geometry
        .solved()
        .map(SolvedSurfaceGeometry::unplaced)
    {
        Some(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
            knot_domains(nurbs)[axis].or(support.stated[axis])
        }
        Some(SolvedSurfaceGeometry::Sphere(_)) => Some(if axis == 0 {
            [0.0, std::f64::consts::TAU]
        } else {
            [-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2]
        }),
        _ => support.stated[axis],
    }
}

/// The point of the support at `uv`.
fn eval_support_point(
    support: &TrimmedSupport<'_, '_>,
    uv: [f64; 2],
    ctx: &DecodeContext<'_>,
) -> Result<Option<Point3>, CodecError> {
    let point = match support.geometry.solved() {
        Some(solved) => finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
            cadmpeg_ir::eval::decode::surface_point(ctx, solved, uv[0], uv[1]),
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
    Ok(point.map(cadmpeg_ir::scalar::FinitePoint3::get))
}

/// The first of the points at `parameters` where all of them lie within
/// `tolerance` of it.
fn common_point(
    parameters: impl Iterator<Item = [f64; 2]>,
    tolerance: f64,
    mut evaluate: impl FnMut([f64; 2]) -> Result<Option<Point3>, CodecError>,
) -> Result<Option<Point3>, CodecError> {
    let mut first: Option<Point3> = None;
    for uv in parameters {
        let Some(point) = evaluate(uv)? else {
            return Ok(None);
        };
        if first.get_or_insert(point).distance(point) > tolerance {
            return Ok(None);
        }
    }
    Ok(first)
}

/// Samples of the isocurve that holds `axis` at `value`, over `along`.
fn isocurve(axis: usize, value: f64, along: [f64; 2]) -> impl Iterator<Item = [f64; 2]> {
    sample_parameters_with(along, ISOCURVE_COLLAPSE_STEPS).map(move |parameter| {
        if axis == 0 {
            [value, parameter]
        } else {
            [parameter, value]
        }
    })
}

/// Closes a recovered 3D boundary loop that meets a single collapsed pole
/// isocurve of a surface periodic/closed on exactly one axis by replacing the
/// degenerate pole visit (where the periodic coordinate is unobservable) with
/// the constant-`q` pole segment joining the incoming and outgoing branches.
fn degenerate_pole_recovered_area(
    points: &[Point3],
    raw_uvs: &[[f64; 2]],
    closed_axes: [Option<f64>; 2],
    domain_spans: [Option<f64>; 2],
    support: &TrimmedSupport<'_, '_>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<SignedArea>, CodecError> {
    if points.len() != raw_uvs.len() || points.len() < 3 {
        return Ok(None);
    }
    let (p_axis, q_axis, period) = match closed_axes {
        [Some(period), None] => (0, 1, period),
        [None, Some(period)] => (1, 0, period),
        _ => return Ok(None),
    };
    if !period.is_finite() || period <= 0.0 {
        return Ok(None);
    }
    let tolerance = support.fit_tolerance;
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Ok(None);
    }
    let (Some(&first_pt), Some(&last_pt)) = (points.first(), points.last()) else {
        return Ok(None);
    };
    if !first_pt.is_finite() || !last_pt.is_finite() || first_pt.distance(last_pt) > tolerance {
        return Ok(None);
    }
    let (Some(q_bounds), Some(p_bounds)) = (
        support_axis_bounds(support, q_axis),
        support_axis_bounds(support, p_axis),
    ) else {
        return Ok(None);
    };
    let mut poles: Vec<(f64, Point3)> = Vec::new();
    for q_end in q_bounds {
        if let Some(anchor) = common_point(isocurve(q_axis, q_end, p_bounds), tolerance, |uv| {
            eval_support_point(support, uv, ctx)
        })? {
            poles.push((q_end, anchor));
        }
    }
    if poles.is_empty() {
        return Ok(None);
    }
    let Some((_, ring_points)) = points.split_last() else {
        return Ok(None);
    };
    let ring_len = ring_points.len();
    let mut is_pole: Vec<Option<usize>> = Vec::new();
    if is_pole.try_reserve_exact(ring_len).is_err() {
        return Ok(None);
    }
    for &point in ring_points {
        let mut best: Option<(usize, f64)> = None;
        for (idx, &(_, anchor)) in poles.iter().enumerate() {
            let distance = point.distance(anchor);
            if distance <= tolerance && best.is_none_or(|(_, best_dist)| distance < best_dist) {
                best = Some((idx, distance));
            }
        }
        is_pole.push(best.map(|(idx, _)| idx));
    }
    let Some(last_pole) = is_pole.last().copied() else {
        return Ok(None);
    };
    let prev_poles = std::iter::once(last_pole).chain(is_pole.iter().copied());
    let Some(start) = is_pole
        .iter()
        .copied()
        .zip(prev_poles)
        .position(|(curr, prev)| curr.is_none() && prev.is_some())
    else {
        return Ok(None);
    };
    let mut non_pole_uvs: Vec<[f64; 2]> = Vec::new();
    let mut pole_idx: Option<usize> = None;
    for idx in (start..ring_len).chain(0..start) {
        match (pole_idx, is_pole[idx]) {
            (None, None) => non_pole_uvs.push(raw_uvs[idx]),
            (None, Some(found)) => pole_idx = Some(found),
            (Some(expected), Some(found)) if found == expected => {}
            (Some(_), _) => return Ok(None),
        }
    }
    let Some(pole_idx) = pole_idx else {
        return Ok(None);
    };
    if non_pole_uvs.len() < 2 {
        return Ok(None);
    }
    let Some(mut unwrapped) = unwrap_recovered_uv(non_pole_uvs, closed_axes, domain_spans) else {
        return Ok(None);
    };
    let (Some(&first_uv), Some(&last_uv)) = (unwrapped.first(), unwrapped.last()) else {
        return Ok(None);
    };
    if (last_uv[p_axis] - first_uv[p_axis]).abs() > period * (1.0 + PARAMETER_RING_CLOSURE_FRACTION)
    {
        return Ok(None);
    }
    let (q_pole, _) = poles[pole_idx];
    let mut pole_last = [0.0; 2];
    pole_last[q_axis] = q_pole;
    pole_last[p_axis] = last_uv[p_axis];
    let mut pole_first = [0.0; 2];
    pole_first[q_axis] = q_pole;
    pole_first[p_axis] = first_uv[p_axis];
    unwrapped.push(pole_last);
    unwrapped.push(pole_first);
    let [width, height] = spans(&unwrapped);
    let extent = width.hypot(height);
    if !extent.is_finite() || extent <= 0.0 {
        return Ok(None);
    }
    Ok(Some(SignedArea {
        twice: polygon_signed_area_twice(&unwrapped),
        extent,
    }))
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
    let raw_uvs = inverted.points;
    let domain_spans = inverted.domain_spans;
    let closed = unwrap_recovered_uv(raw_uvs.clone(), closed_axes, domain_spans)
        .and_then(|unwrapped| closed_parameter_area(&unwrapped, closed_axes));
    let area = match closed {
        Some(area) => Some(area),
        None => degenerate_pole_recovered_area(
            &points,
            &raw_uvs,
            closed_axes,
            domain_spans,
            support,
            ctx,
        )?,
    };
    Ok(area.map(|area| match support.geometry.solved() {
        Some(solved) => SignedArea {
            twice: support_oriented_area(area.twice, solved),
            ..area
        },
        None => area,
    }))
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
    let (closed, open) = match (support, closed_axes) {
        (
            SolvedSurfaceGeometry::Plane(_)
            | SolvedSurfaceGeometry::Cylinder(_)
            | SolvedSurfaceGeometry::Cone(_),
            _,
        )
        | (SolvedSurfaceGeometry::Nurbs(_), [None, None]) => return Ok(true),
        (SolvedSurfaceGeometry::Nurbs(_), [Some(_), None]) => (0, 1),
        (SolvedSurfaceGeometry::Nurbs(_), [None, Some(_)]) => (1, 0),
        _ => return Ok(false),
    };
    let (Some(along), Some(ends)) = (stated[closed], stated[open]) else {
        return Ok(false);
    };
    for end in ends {
        let pole = common_point(isocurve(open, end, along), resolution, |[u, v]| {
            Ok(finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::decode::surface_point(ctx, support, u, v),
            )?)?
            .map(cadmpeg_ir::scalar::FinitePoint3::get))
        })?;
        if pole.is_none() {
            return Ok(true);
        }
    }
    Ok(false)
}

type CachedAreaPartials<'a> = (
    &'a [[f64; 2]],
    &'a [Option<[cadmpeg_ir::scalar::FiniteVector3; 2]>],
);

/// Whether the parameter area of a loop is larger than an error of `apart`
/// millimetres in every one of its `points` can give. The area scales to model
/// space by the least area element of the support at the loop.
fn area_exceeds_distance(
    area: SignedArea,
    points: &[Point3],
    image: &[[f64; 2]],
    cached: Option<CachedAreaPartials<'_>>,
    support: &SolvedSurfaceGeometry,
    apart: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let mut element = f64::INFINITY;
    for (index, &[u, v]) in image.iter().enumerate() {
        let reused = cached.and_then(|(raw, cached_partials)| {
            let raw_uv = *raw.get(index)?;
            if raw_uv[0].to_bits() == u.to_bits() && raw_uv[1].to_bits() == v.to_bits() {
                cached_partials.get(index).copied().flatten()
            } else {
                None
            }
        });
        let area_element = if let Some([du, dv]) = reused {
            if let Some(limit) = ctx.resource_refusal() {
                return Err(limit.into());
            }
            du.cross(dv.get()).norm()
        } else {
            let Some(partials) = finite_or_refusal(cadmpeg_ir::eval::decode::outer_refusal(
                cadmpeg_ir::eval::surface_partials(EvaluationAdmission::Decode(ctx), support, u, v),
            )?)?
            else {
                return Ok(false);
            };
            partials.du.cross(partials.dv.get()).norm()
        };
        element = element.min(area_element);
    }
    let perimeter: f64 = points
        .windows(2)
        .map(|pair| pair[0].distance(pair[1]))
        .sum();
    Ok(0.5 * area.twice.abs() * element > perimeter * apart)
}

/// `points` taken back under `placements`, outermost first. `None` where a
/// placement has no inverse or carries a point out of range.
fn under_placements(points: &[Point3], placements: &[Transform]) -> Option<Vec<Point3>> {
    let back = placements
        .iter()
        .map(|placement| placement.try_inverse_affine())
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    points
        .iter()
        .map(|&point| {
            back.iter().try_fold(point, |point, placement| {
                placement
                    .apply_point(point)
                    .map(cadmpeg_ir::scalar::FinitePoint3::get)
            })
        })
        .collect()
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
    // A placed support keeps the parameters of its carrier, and du x dv is its
    // normal, so the loop taken back under the placements winds there as here.
    let (support, placements) = support.unplaced_with_placements();
    let affine_nurbs = match support {
        SolvedSurfaceGeometry::Nurbs(nurbs) => AffineNurbsPlane::try_from(nurbs),
        _ => None,
    };
    let stated = match support {
        SolvedSurfaceGeometry::Nurbs(nurbs) => knot_domains(nurbs),
        _ => [None, None],
    };
    let closed_axes = if affine_nurbs
        .as_ref()
        .is_some_and(|affine| affine.is_open_at_resolution(resolution))
    {
        if let Some(limit) = ctx.resource_refusal() {
            return Err(limit.into());
        }
        [None, None]
    } else {
        solved_closed_axes(support, stated, resolution, ctx)?
    };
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
    let Some(points) = under_placements(&points, &placements) else {
        return unresolved;
    };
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
    let Some((image, apart)) = invert_model_points_on_solved(
        &points,
        support,
        stated,
        fit_tolerance,
        affine_nurbs.as_ref(),
        ctx,
    )?
    else {
        return unresolved;
    };
    let InvertedUvImage {
        points: recovered_points,
        raw_points,
        partials: cached_partials,
        domain_spans,
    } = image;
    let Some(uvs) = unwrap_recovered_uv(recovered_points, closed_axes, domain_spans) else {
        return unresolved;
    };
    let Some(area) = closed_parameter_area(&uvs, closed_axes) else {
        return unresolved;
    };
    let area_ok = if let Some(affine) = affine_nurbs.as_ref() {
        let perimeter: f64 = points
            .windows(2)
            .map(|pair| pair[0].distance(pair[1]))
            .sum();
        0.5 * area.twice.abs() * affine.area_element > perimeter * apart
    } else {
        area_exceeds_distance(
            area,
            &points,
            &uvs,
            raw_points.as_deref().zip(cached_partials.as_deref()),
            support,
            apart,
            ctx,
        )?
    };
    if !area_ok {
        return unresolved;
    }
    let area = SignedArea {
        twice: support_oriented_area(area.twice, support),
        ..area
    };
    Ok(winding_from_area(Some(area), outer))
}

fn support_oriented_area(twice_area: f64, support: &SolvedSurfaceGeometry) -> f64 {
    match support.unplaced() {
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
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return Ok(None);
    };
    if points.len() < 3 {
        return Ok(None);
    }
    let [width, height] = spans(points);
    let extent = width.hypot(height);
    if !extent.is_finite() || extent <= 0.0 {
        return Ok(None);
    }
    let fixed_axis_aligned = [(0, 1), (1, 0)].into_iter().any(|(axis, other)| {
        let gap = (last[axis] - first[axis]).abs();
        let other_gap = (last[other] - first[other]).abs();
        gap.is_finite()
            && other_gap.is_finite()
            && gap <= PARAMETER_RING_CLOSURE_FRACTION * extent
            && other_gap > PARAMETER_RING_CLOSURE_FRACTION * extent
    });
    if !fixed_axis_aligned {
        return Ok(None);
    }
    let tolerance = support.fit_tolerance;
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Ok(None);
    }
    let chord = sample_parameters_with([0.0, 1.0], ISOCURVE_COLLAPSE_STEPS)
        .map(|fraction| [0, 1].map(|axis| first[axis] + (last[axis] - first[axis]) * fraction));
    if common_point(chord, tolerance, |uv| eval_support_point(support, uv, ctx))?.is_none() {
        return Ok(None);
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
    if closed_axes.iter().all(Option::is_none) || points.len() < 2 {
        return None;
    }
    let spans = spans(points);
    if !spans.iter().all(|span| span.is_finite()) {
        return None;
    }
    let mut unwrapped: Vec<[f64; 2]> = Vec::new();
    unwrapped.try_reserve_exact(points.len()).ok()?;
    let mut offsets = [0.0_f64; 2];
    let mut shifted = false;
    for &point in points {
        let mut current = [point[0] + offsets[0], point[1] + offsets[1]];
        if let Some(previous) = unwrapped.last().copied() {
            for (axis, other) in [(0, 1), (1, 0)] {
                let Some(period) = closed_axes[axis] else {
                    continue;
                };
                if !period.is_finite() || period <= 0.0 {
                    continue;
                }
                let delta = current[axis] - previous[axis];
                let shift = whole_periods(delta, period);
                if shift == 0.0 {
                    continue;
                }
                let residual = (delta - shift).abs();
                let other_gap = (current[other] - previous[other]).abs();
                let other_ref = spans[other].max(period);
                if residual <= PARAMETER_RING_CLOSURE_FRACTION * period
                    && other_gap <= PARAMETER_RING_CLOSURE_FRACTION * other_ref
                {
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
        let Some(other_axis) = 1_usize.checked_sub(axis) else {
            return Ok(windings);
        };
        let Some(extremes) = boundary_extremes(items, other_axis) else {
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
            let left_above = band_above(turn.axis, turn.forward, normal_reversed);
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
