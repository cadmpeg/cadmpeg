// SPDX-License-Identifier: Apache-2.0
//! Refinement of a native intersection chart onto its two support surfaces.
//!
//! A chart is a polyline cache of the exact intersection of the supports. Its
//! points depart from the supports by up to the chart's stated fit bound. The
//! refinement moves each chart point onto both supports and bisects each
//! segment until the chord stays within a target of the supports. Two solved
//! surfaces take alternating projection; a pair with a linear sweep, the offset
//! of one, or a rolling-ball blend takes the intersection solve of `cadmpeg-ir`.

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::{finite_or_refusal, SurfaceIntersection};
use cadmpeg_ir::geometry::legacy_cache::LegacyCache;
use cadmpeg_ir::geometry::nurbs::{linear_knots, NurbsCurve};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::units::FinitePoint3;

use crate::chart::Chart;
use crate::geometry::{self, Nodes};

// resource-cap: MAX_SNAP_ITERATIONS = 4
const MAX_SNAP_ITERATIONS: usize = 64;

// resource-cap: MAX_TRACE_POINTS = 4
const MAX_TRACE_POINTS: usize = 16_384;

// resource-cap: MAX_TRACE_DEPTH = 4
const MAX_TRACE_DEPTH: u32 = 16;

// resource-cap: MAX_CHART_WORK = 4
const MAX_CHART_WORK: usize = 1 << 24;

// resource-cap: MAX_MODEL_CHART_WORK = 4
pub(crate) const MAX_MODEL_CHART_WORK: usize = 1 << 28;

/// Least part of a stored chord that the moved chord must still advance.
const MIN_CHORD_PROGRESS: f64 = 0.1;

const EPS_SNAP_MM: f64 = 1.0e-8;

const REACH_PER_FIT: f64 = 4.0;

const REACH_UNSTATED_MM: f64 = 1.0;

pub(crate) struct Traced {
    pub(crate) curve: NurbsCurve,
    pub(crate) departure: f64,
    pub(crate) range: [f64; 2],
}

fn project(
    ctx: &DecodeContext<'_>,
    surface: &SolvedSurfaceGeometry,
    point: Point3,
    seed: &mut Option<Point2>,
) -> Result<Option<Point3>, CodecError> {
    let SolvedSurfaceGeometry::Nurbs(nurbs) = surface else {
        return Ok(surface.nearest_point(point).map(FinitePoint3::get));
    };
    let Some(uv) = cadmpeg_ir::eval::nurbs_surface_parameter_near_point(ctx, nurbs, point, *seed)?
    else {
        return Ok(None);
    };
    let uv = uv.get();
    *seed = Some(uv);
    Ok(
        finite_or_refusal(cadmpeg_ir::eval::decode::nurbs_surface_point(
            ctx, nurbs, uv.u, uv.v,
        ))?
        .map(FinitePoint3::get),
    )
}

type Seeds = [Option<Point2>; 2];

/// The two supports of a chart, with what one solve carries to the next.
pub(crate) enum Supports<'s, 'ctx, 'arena> {
    Solved([&'s SolvedSurfaceGeometry; 2], Seeds),
    /// A pair with a support that has no solved carrier, and the fit bound in
    /// millimetres that the chart states, or zero.
    Model(Box<SurfaceIntersection<'s, 'ctx, 'arena>>, f64),
}

impl Supports<'_, '_, '_> {
    /// The stated fit bound of a `Model` pair.
    fn stated(&self) -> Option<f64> {
        match *self {
            Self::Solved(..) => None,
            Self::Model(_, stated) => Some(stated),
        }
    }
}

impl<'s> From<[&'s SolvedSurfaceGeometry; 2]> for Supports<'s, '_, '_> {
    fn from(surfaces: [&'s SolvedSurfaceGeometry; 2]) -> Self {
        Self::Solved(surfaces, [None, None])
    }
}

fn snap(
    ctx: &DecodeContext<'_>,
    supports: &mut Supports<'_, '_, '_>,
    point: Point3,
    reach: f64,
) -> Result<Option<Point3>, CodecError> {
    match supports {
        Supports::Solved(surfaces, seeds) => alternate(ctx, *surfaces, point, reach, seeds),
        Supports::Model(pair, _) => Ok(finite_or_refusal(pair.point_near(point))?
            .flatten()
            .filter(|on_both| on_both.distance(point) <= reach)),
    }
}

fn alternate(
    ctx: &DecodeContext<'_>,
    supports: [&SolvedSurfaceGeometry; 2],
    point: Point3,
    reach: f64,
    seeds: &mut Seeds,
) -> Result<Option<Point3>, CodecError> {
    let mut current = point;
    let mut previous: Option<(Point3, f64)> = None;
    for _ in 0..MAX_SNAP_ITERATIONS {
        let Some(first) = project(ctx, supports[0], current, &mut seeds[0])? else {
            return Ok(None);
        };
        let Some(second) = project(ctx, supports[1], first, &mut seeds[1])? else {
            return Ok(None);
        };
        let gap = first.distance(second);
        if gap <= EPS_SNAP_MM {
            return Ok((second.distance(point) <= reach).then_some(second));
        }
        if second.distance(point) > reach {
            return Ok(None);
        }
        current = previous
            .filter(|(_, wider)| gap < *wider)
            .map(|(before, wider)| {
                second.translated(second.vector_from(before), gap / (wider - gap))
            })
            .filter(|crossing| crossing.distance(point) <= reach)
            .unwrap_or(second);
        previous = Some((second, gap));
    }
    Ok(None)
}

fn points_and_parameters(curve: &NurbsCurve) -> Option<(Vec<Point3>, Vec<f64>)> {
    if curve.degree() != 1 || curve.weights().is_some() {
        return None;
    }
    let points: Vec<Point3> = curve
        .control_points()
        .into_iter()
        .map(cadmpeg_ir::units::FinitePoint3::get)
        .collect();
    let knots = curve.knots().as_slice();
    let parameters = knots.get(1..=points.len())?.to_vec();
    (points.len() >= 2 && parameters.windows(2).all(|pair| pair[0] < pair[1]))
        .then_some((points, parameters))
}

fn rebuild(curve: &NurbsCurve, points: Vec<Point3>, parameters: &[f64]) -> Option<NurbsCurve> {
    let knots = linear_knots(parameters.iter().copied());
    let closed = curve.periodic() && points.first() == points.last();
    NurbsCurve::from_lanes(1, knots, points, None, closed).ok()
}

fn midpoint(from: Point3, to: Point3) -> Point3 {
    Point3::new(
        0.5 * (from.x + to.x),
        0.5 * (from.y + to.y),
        0.5 * (from.z + to.z),
    )
}

/// The chart moved onto both supports, or `None` where the solve fails or the
/// result would depart further from the supports than the stored chart. A
/// `Model` pair keeps the stored end points, and with a rolling ball all stored
/// points; a chord that ends on a point off the supports is as close to them as
/// that point.
pub(crate) fn refine<'s, 'ctx, 'arena: 'ctx>(
    ctx: &DecodeContext<'_>,
    supports: impl Into<Supports<'s, 'ctx, 'arena>>,
    chart: &NurbsCurve,
    ends: Option<[Point3; 2]>,
    target: f64,
    reach: f64,
) -> Result<Option<Traced>, CodecError> {
    let Some((points, parameters)) = points_and_parameters(chart) else {
        return Ok(None);
    };
    let last_index = points.len() - 1;
    let ring = points.first() == points.last();
    let mut supports: Supports<'s, 'ctx, 'arena> = supports.into();
    let stated = supports.stated();
    let keeps_stored = matches!(&supports, Supports::Model(pair, _) if pair.has_rolling_ball());
    let mut snapped = Vec::with_capacity(points.len() + 2);
    for (index, point) in points.iter().enumerate() {
        if index == last_index && ring {
            snapped.push(snapped[0]);
            continue;
        }
        let Some(moved) = snap(ctx, &mut supports, *point, reach)? else {
            return Ok(None);
        };
        snapped.push(moved);
    }
    let mut gaps = vec![0.0_f64; snapped.len()];
    let (mut departure_limit, mut vertex_limit) = (f64::INFINITY, f64::INFINITY);
    if let Some(stated) = stated {
        departure_limit = points
            .iter()
            .zip(&snapped)
            .map(|(point, moved)| point.distance(*moved))
            .fold(target, f64::max);
        for pair in points.windows(2) {
            let chord = midpoint(pair[0], pair[1]);
            let Some(moved) = snap(ctx, &mut supports, chord, reach)? else {
                return Ok(None);
            };
            departure_limit = departure_limit.max(moved.distance(chord));
        }
        vertex_limit = departure_limit.max(stated);
        for (index, point) in points.iter().enumerate() {
            if keeps_stored || index == 0 || index == last_index {
                gaps[index] = point.distance(snapped[index]);
                snapped[index] = *point;
            }
        }
        let ordered = points
            .windows(2)
            .zip(snapped.windows(2))
            .all(|(stored, moved)| {
                let chord = stored[1].vector_from(stored[0]);
                moved[1].vector_from(moved[0]).dot(chord) > MIN_CHORD_PROGRESS * chord.dot(chord)
            });
        if !ordered {
            return Ok(None);
        }
    }
    let mut working_parameters = parameters.clone();
    let mut restore = [points[0], points[last_index]];
    let mut vertex_gap = 0.0_f64;
    let length: f64 = points
        .windows(2)
        .map(|pair| pair[0].distance(pair[1]))
        .sum();
    if let (Some(vertices), false, true) = (ends, ring, length > 0.0) {
        let gauge = (parameters[last_index] - parameters[0]) / length;
        for vertex in vertices {
            let Some(moved) = snap(ctx, &mut supports, vertex, reach)? else {
                continue;
            };
            let count = snapped.len();
            let gap = vertex.distance(moved);
            let near = snapped
                .iter()
                .zip(&gaps)
                .filter(|(point, gap)| point.distance(moved) <= target + **gap)
                .map(|(point, _)| point.distance(vertex))
                .reduce(f64::min);
            if let Some(near) = near {
                if stated.is_some() && near <= vertex_limit {
                    vertex_gap = vertex_gap.max(near);
                }
                continue;
            }
            // A vertex further off than the stored chart allows ends the chart
            // on the supports beside it.
            let (end, end_gap) = match stated {
                Some(_) if gap <= vertex_limit => (vertex, gap),
                _ => (moved, 0.0),
            };
            let mut best: Option<(usize, f64, f64)> = None;
            for index in 0..count - 1 {
                let span = snapped[index + 1].vector_from(snapped[index]);
                let square = span.dot(span);
                let along = moved.vector_from(snapped[index]).dot(span);
                if square > 0.0 && along > 0.0 && along < square {
                    let fraction = along / square;
                    let foot = snapped[index].translated(span, fraction);
                    let miss = foot.distance(moved);
                    if best.is_none_or(|(_, _, nearest)| miss < nearest) {
                        best = Some((index, fraction, miss));
                    }
                }
            }
            if let Some((index, fraction, _)) = best.filter(|(_, _, miss)| *miss <= reach) {
                let parameter = working_parameters[index]
                    + fraction * (working_parameters[index + 1] - working_parameters[index]);
                working_parameters.insert(index + 1, parameter);
                snapped.insert(index + 1, moved);
                gaps.insert(index + 1, 0.0);
                if gap <= vertex_limit {
                    vertex_gap = vertex_gap.max(gap);
                }
                continue;
            }
            let beyond = |end: usize, inner: usize| {
                moved
                    .vector_from(snapped[end])
                    .dot(snapped[end].vector_from(snapped[inner]))
                    > 0.0
            };
            let nearer_back = moved.distance(snapped[count - 1]) <= moved.distance(snapped[0]);
            if nearer_back && beyond(count - 1, count - 2) {
                let tail =
                    working_parameters[count - 1] + moved.distance(snapped[count - 1]) * gauge;
                working_parameters.push(tail);
                snapped.push(end);
                gaps.push(end_gap);
                departure_limit = departure_limit.max(end_gap);
                restore[1] = vertex;
            } else if !nearer_back && beyond(0, 1) {
                working_parameters.insert(
                    0,
                    working_parameters[0] - moved.distance(snapped[0]) * gauge,
                );
                snapped.insert(0, end);
                gaps.insert(0, end_gap);
                departure_limit = departure_limit.max(end_gap);
                restore[0] = vertex;
            }
        }
    }
    let mut refined_points = vec![snapped[0]];
    let mut refined_parameters = vec![working_parameters[0]];
    let mut departure = 0.0_f64;
    for index in 1..snapped.len() {
        let mut pending = vec![(
            (working_parameters[index - 1], snapped[index - 1]),
            (working_parameters[index], snapped[index]),
            [gaps[index - 1], gaps[index]],
            0_u32,
        )];
        while let Some(((start, from), (end, to), [from_gap, to_gap], depth)) = pending.pop() {
            let chord = midpoint(from, to);
            let middle = 0.5 * (start + end);
            let Some(moved) = snap(ctx, &mut supports, chord, reach)? else {
                return Ok(None);
            };
            let span = to.vector_from(from);
            let along = moved.vector_from(from).dot(span);
            let inside = along > 0.0 && along < span.dot(span) && middle > start && middle < end;
            let distance = moved.distance(chord);
            if distance <= target.max(from_gap).max(to_gap) {
                departure = departure.max(distance);
            } else if !inside {
                return Ok(None);
            } else if depth >= MAX_TRACE_DEPTH
                || refined_points.len() + pending.len() + (snapped.len() - 1 - index) + 2
                    >= MAX_TRACE_POINTS
            {
                departure = departure.max(distance);
            } else {
                pending.push(((middle, moved), (end, to), [0.0, to_gap], depth + 1));
                pending.push(((start, from), (middle, moved), [from_gap, 0.0], depth + 1));
                continue;
            }
            refined_points.push(to);
            refined_parameters.push(end);
        }
    }
    let range = [
        refined_parameters[0],
        refined_parameters[refined_parameters.len() - 1],
    ];
    if stated.is_none() {
        refined_points[0] = restore[0];
        let last = refined_points.len() - 1;
        refined_points[last] = restore[1];
    }
    let Some(curve) = rebuild(chart, refined_points, &refined_parameters) else {
        return Ok(None);
    };
    let departure = match supports {
        Supports::Solved(surfaces, _) => {
            self::departure(ctx, surfaces, &curve)?.unwrap_or(departure)
        }
        Supports::Model(..) if departure > departure_limit => return Ok(None),
        Supports::Model(..) => gaps.into_iter().fold(departure, f64::max),
    }
    .max(vertex_gap);
    Ok(Some(Traced {
        curve,
        departure,
        range,
    }))
}

fn reach(chart: &Chart) -> f64 {
    chart.fit.as_ref().map_or(REACH_UNSTATED_MM, |fit| {
        REACH_PER_FIT * fit.fit_tolerance().get()
    })
}

/// The refinement of `chart` on the surfaces `supports` of `model`, for a pair
/// that has a support without a solved carrier. `work` serves all charts of a
/// model; a chart that it cannot pay stays as stored.
pub(crate) fn refine_on_model(
    ctx: &DecodeContext<'_>,
    model: &ModelIndex<'_>,
    supports: &[SurfaceId; 2],
    chart: &Chart,
    ends: Option<[Point3; 2]>,
    document_linear: f64,
    work: &WorkBudget,
) -> Result<Option<Traced>, CodecError> {
    let stated = chart
        .fit
        .as_ref()
        .map_or(0.0, |fit| fit.fit_tolerance().get());
    let work = work.charging_slice(MAX_CHART_WORK);
    let refined =
        EvaluationAdmission::Decode(ctx).within_work_slice::<_, Point3>(&work, |admission| {
            let pair = SurfaceIntersection::of_model(admission, model, supports)?;
            Ok(refine(
                ctx,
                Supports::Model(Box::new(pair), stated),
                &chart.curve,
                ends,
                0.5 * document_linear,
                reach(chart),
            ))
        });
    finite_or_refusal(refined)?.unwrap_or(Ok(None))
}

/// Moves `chart` onto its supports. `on_model` is the refinement of a chart
/// that has a support without a solved carrier.
pub(crate) fn conform(
    ctx: &DecodeContext<'_>,
    nodes: &Nodes<'_>,
    chart: &mut Chart,
    ends: Option<[Point3; 2]>,
    document_linear: f64,
    on_model: Option<Traced>,
) -> Result<Option<(f64, bool)>, CodecError> {
    let stated = chart.fit.as_ref().map(|fit| fit.fit_tolerance().get());
    let surfaces = chart.supports.map(|index| {
        nodes
            .get(&index)
            .copied()
            .and_then(|node| geometry::surface(nodes, node))
    });
    let solved = match &surfaces {
        [Some(SurfaceGeometry::Solved(first)), Some(SurfaceGeometry::Solved(second))] => {
            Some([first, second])
        }
        _ => None,
    };
    let traced = match solved {
        Some(supports) => refine(
            ctx,
            supports,
            &chart.curve,
            ends,
            0.5 * document_linear,
            reach(chart),
        )?,
        None => on_model,
    };
    if let Some(traced) = traced {
        if let Ok(fit) = LegacyCache::try_new(traced.departure) {
            chart.fit = Some(fit);
            chart.curve = traced.curve;
            chart.range = traced.range;
            return Ok(Some((traced.departure, true)));
        }
    }
    let measured = match solved {
        Some(supports) => departure(ctx, supports, &chart.curve)?,
        None => None,
    };
    Ok(measured.or(stated).map(|measured| (measured, false)))
}

pub(crate) fn departure(
    ctx: &DecodeContext<'_>,
    supports: [&SolvedSurfaceGeometry; 2],
    curve: &NurbsCurve,
) -> Result<Option<f64>, CodecError> {
    let Some((points, _)) = points_and_parameters(curve) else {
        return Ok(None);
    };
    let mut seeds: Seeds = [None, None];
    let mut worst = 0.0_f64;
    let mut probes = Vec::with_capacity(2 * points.len());
    for (index, point) in points.iter().enumerate() {
        probes.push(*point);
        if let Some(next) = points.get(index + 1) {
            probes.push(midpoint(*point, *next));
        }
    }
    for probe in probes {
        for (support, seed) in supports.into_iter().zip(&mut seeds) {
            let Some(foot) = project(ctx, support, probe, seed)? else {
                return Ok(None);
            };
            worst = worst.max(foot.distance(probe));
        }
    }
    Ok(Some(worst))
}

#[cfg(test)]
mod tests;
