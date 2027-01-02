// SPDX-License-Identifier: Apache-2.0
//! Refinement of a native intersection chart onto its two support surfaces.
//!
//! A chart is a polyline cache of the exact intersection of the supports. Its
//! points depart from the supports by up to the chart's stated fit bound. The
//! refinement moves each chart point onto both supports and bisects each
//! segment until the chord stays within a target of the supports. Two solved
//! surfaces take alternating projection; a pair with a linear sweep, the offset
//! of one, or a rolling-ball blend takes the intersection solve of `cadmpeg-ir`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::{finite_or_refusal, SurfaceIntersection};
use cadmpeg_ir::geometry::analytic::Nappe;
use cadmpeg_ir::geometry::legacy_cache::LegacyCache;
use cadmpeg_ir::geometry::nurbs::{linear_knots, NurbsCurve};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::FinitePoint3;

use crate::carrier;
use crate::carrier::Nodes;
use crate::chart::Chart;
use crate::polyline::{halve, midpoint, Middle};

// resource-cap: MAX_SNAP_ITERATIONS = 4
const MAX_SNAP_ITERATIONS: usize = 64;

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
    nappe: &mut Option<Nappe>,
) -> Result<Option<Point3>, CodecError> {
    let SolvedSurfaceGeometry::Nurbs(nurbs) = surface else {
        if nappe.is_none() {
            *nappe = surface.nappe_at(point);
        }
        return Ok(surface.foot(point, *nappe).map(FinitePoint3::get));
    };
    let Some(uv) =
        cadmpeg_ir::eval::nurbs_surface_parameter_and_point_near_point(ctx, nurbs, point, *seed)
            .map(|found| found.map(|(uv, _)| uv))?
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
type Nappes = [Option<Nappe>; 2];

/// The two supports of a chart, with what one solve carries to the next.
pub(crate) enum Supports<'s, 'ctx, 'arena> {
    Solved([&'s SolvedSurfaceGeometry; 2], Seeds, Nappes),
    /// A pair with a support that has no solved carrier, and the fit bound of
    /// the chart in millimetres.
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
        Self::Solved(surfaces, [None, None], [None, None])
    }
}

fn snap(
    ctx: &DecodeContext<'_>,
    supports: &mut Supports<'_, '_, '_>,
    point: Point3,
    reach: f64,
) -> Result<Option<Point3>, CodecError> {
    match supports {
        Supports::Solved(surfaces, seeds, nappes) => {
            alternate(ctx, *surfaces, point, reach, seeds, nappes)
        }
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
    nappes: &mut Nappes,
) -> Result<Option<Point3>, CodecError> {
    Ok(cadmpeg_ir::eval::normal_pair::alternate_projection(
        point,
        MAX_SNAP_ITERATIONS,
        Some(reach),
        |_| EPS_SNAP_MM,
        |side, at| {
            let (Some(&support), Some(seed), Some(nappe)) = (
                supports.get(side),
                seeds.get_mut(side),
                nappes.get_mut(side),
            ) else {
                return Ok(None);
            };
            Ok::<_, CodecError>(project(ctx, support, at, seed, nappe)?.map(|foot| (foot, ())))
        },
    )?
    .map(|[_, (found, ())]| found))
}

fn points_and_parameters(curve: &NurbsCurve) -> Option<(Vec<Point3>, Vec<f64>)> {
    if curve.degree() != 1 || curve.weights().is_some() {
        return None;
    }
    let points: Vec<Point3> = curve
        .control_points()
        .into_iter()
        .map(cadmpeg_ir::scalar::FinitePoint3::get)
        .collect();
    let knots = curve.knots().as_slice();
    let parameters = knots.get(1..=points.len())?.to_vec();
    (points.len() >= 2
        && parameters
            .windows(2)
            .all(|pair| matches!(pair, [a, b] if a < b)))
    .then_some((points, parameters))
}

fn rebuild(points: Vec<Point3>, parameters: &[f64]) -> Option<NurbsCurve> {
    let knots = linear_knots(parameters.iter().copied());
    NurbsCurve::from_lanes(1, knots, points, None, false).ok()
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
    let Some(last_index) = points.len().checked_sub(1) else {
        return Ok(None);
    };
    let ring = points.first() == points.last();
    let mut supports: Supports<'s, 'ctx, 'arena> = supports.into();
    let stated = supports.stated();
    let keeps_stored = matches!(&supports, Supports::Model(pair, _) if pair.has_rolling_ball());
    let mut snapped = Vec::new();
    for (index, point) in points.iter().enumerate() {
        if index == last_index && ring {
            let Some(&first) = snapped.first() else {
                return Ok(None);
            };
            snapped.push(first);
            continue;
        }
        let Some(moved) = snap(ctx, &mut supports, *point, reach)? else {
            return Ok(None);
        };
        snapped.push(moved);
    }
    let mut gaps: Vec<f64> = snapped.iter().map(|_| 0.0_f64).collect();
    let (mut departure_limit, mut vertex_limit) = (f64::INFINITY, f64::INFINITY);
    if let Some(stated) = stated {
        departure_limit = points
            .iter()
            .zip(&snapped)
            .map(|(point, moved)| point.distance(*moved))
            .fold(target, f64::max);
        for pair in points.windows(2) {
            let [a, b] = pair else {
                continue;
            };
            let chord = midpoint(*a, *b);
            let Some(moved) = snap(ctx, &mut supports, chord, reach)? else {
                return Ok(None);
            };
            departure_limit = departure_limit.max(moved.distance(chord));
        }
        vertex_limit = departure_limit.max(stated);
        for (index, point) in points.iter().enumerate() {
            if keeps_stored || index == 0 || index == last_index {
                if let (Some(gap), Some(slot)) = (gaps.get_mut(index), snapped.get_mut(index)) {
                    *gap = point.distance(*slot);
                    *slot = *point;
                }
            }
        }
        let ordered = points
            .windows(2)
            .zip(snapped.windows(2))
            .all(|(stored, moved)| {
                let ([s0, s1], [m0, m1]) = (stored, moved) else {
                    return false;
                };
                let chord = s1.vector_from(*s0);
                m1.vector_from(*m0).dot(chord) > MIN_CHORD_PROGRESS * chord.dot(chord)
            });
        if !ordered {
            return Ok(None);
        }
    }
    let mut working_parameters = parameters.clone();
    let (Some(&first_point), Some(&last_point)) = (points.first(), points.last()) else {
        return Ok(None);
    };
    let mut restore = [first_point, last_point];
    let mut vertex_gap = 0.0_f64;
    let length: f64 = points
        .windows(2)
        .filter_map(|pair| match pair {
            [a, b] => Some(a.distance(*b)),
            _ => None,
        })
        .sum();
    if let (Some(vertices), false, true) = (ends, ring, length > 0.0) {
        let (Some(&first_param), Some(&last_param)) = (parameters.first(), parameters.last())
        else {
            return Ok(None);
        };
        let gauge = (last_param - first_param) / length;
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
            for (index, window) in snapped.windows(2).enumerate() {
                let [w0, w1] = window else {
                    continue;
                };
                let span = w1.vector_from(*w0);
                let square = span.dot(span);
                let along = moved.vector_from(*w0).dot(span);
                if square > 0.0 && along > 0.0 && along < square {
                    let fraction = along / square;
                    let foot = w0.translated(span, fraction);
                    let miss = foot.distance(moved);
                    if best.is_none_or(|(_, _, nearest)| miss < nearest) {
                        best = Some((index, fraction, miss));
                    }
                }
            }
            if let Some((index, fraction, _)) = best.filter(|(_, _, miss)| *miss <= reach) {
                let Some(next) = index.checked_add(1) else {
                    continue;
                };
                let (Some(&wp_index), Some(&wp_next)) =
                    (working_parameters.get(index), working_parameters.get(next))
                else {
                    continue;
                };
                let parameter = wp_index + fraction * (wp_next - wp_index);
                working_parameters.insert(next, parameter);
                snapped.insert(next, moved);
                gaps.insert(next, 0.0);
                if gap <= vertex_limit {
                    vertex_gap = vertex_gap.max(gap);
                }
                continue;
            }
            let beyond = |end: usize, inner: usize| {
                let (Some(&s_end), Some(&s_inner)) = (snapped.get(end), snapped.get(inner)) else {
                    return false;
                };
                moved.vector_from(s_end).dot(s_end.vector_from(s_inner)) > 0.0
            };
            let (Some(last), Some(prev)) = (count.checked_sub(1), count.checked_sub(2)) else {
                continue;
            };
            let (Some(&s_first), Some(&s_last)) = (snapped.first(), snapped.get(last)) else {
                continue;
            };
            let nearer_back = moved.distance(s_last) <= moved.distance(s_first);
            if nearer_back && beyond(last, prev) {
                let Some(&wp_last) = working_parameters.get(last) else {
                    continue;
                };
                let tail = wp_last + moved.distance(s_last) * gauge;
                working_parameters.push(tail);
                snapped.push(end);
                gaps.push(end_gap);
                departure_limit = departure_limit.max(end_gap);
                restore[1] = vertex;
            } else if !nearer_back && beyond(0, 1) {
                let Some(&wp_first) = working_parameters.first() else {
                    continue;
                };
                working_parameters.insert(0, wp_first - moved.distance(s_first) * gauge);
                snapped.insert(0, end);
                gaps.insert(0, end_gap);
                departure_limit = departure_limit.max(end_gap);
                restore[0] = vertex;
            }
        }
    }
    let Some(mut halved) = halve(
        &working_parameters,
        &snapped,
        |index| gaps.get(index).copied().unwrap_or(0.0),
        target,
        MAX_TRACE_DEPTH,
        |span| {
            let chord = span.chord_middle();
            let Some(moved) = snap(ctx, &mut supports, chord, reach)? else {
                return Ok(Middle::Refuse);
            };
            let line = span.to.vector_from(span.from);
            let along = moved.vector_from(span.from).dot(line);
            let inside = along > 0.0 && along < line.dot(line) && span.divides();
            Ok(if inside || moved.distance(chord) <= span.limit(target) {
                Middle::At(moved)
            } else {
                Middle::Refuse
            })
        },
    )?
    else {
        return Ok(None);
    };
    let (Some(&first_param), Some(&last_param)) =
        (halved.parameters.first(), halved.parameters.last())
    else {
        return Ok(None);
    };
    let range = [first_param, last_param];
    if stated.is_none() {
        if let Some(first) = halved.points.first_mut() {
            *first = restore[0];
        }
        if let Some(last) = halved.points.last_mut() {
            *last = restore[1];
        }
    }
    let Some(curve) = rebuild(halved.points, &halved.parameters) else {
        return Ok(None);
    };
    let departure = halved.departure;
    let departure = match supports {
        Supports::Solved(surfaces, _, _) => {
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
    REACH_PER_FIT * chart.fit.fit_tolerance().get()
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
    let stated = chart.fit.fit_tolerance().get();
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
) -> Result<f64, CodecError> {
    let stated = chart.fit.fit_tolerance().get();
    let surfaces = chart.supports.map(|index| {
        nodes
            .get(&index)
            .copied()
            .and_then(|node| carrier::surface(nodes, node))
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
            chart.fit = fit;
            chart.curve = traced.curve;
            chart.range = traced.range;
            return Ok(traced.departure);
        }
    }
    let measured = match solved {
        Some(supports) => departure(ctx, supports, &chart.curve)?,
        None => None,
    };
    Ok(measured.unwrap_or(stated))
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
    let mut nappes: Nappes = [None, None];
    let mut worst = 0.0_f64;
    let mut probes = Vec::new();
    for pair in points.windows(2) {
        let [a, b] = pair else {
            continue;
        };
        probes.push(*a);
        probes.push(midpoint(*a, *b));
    }
    if let Some(&last) = points.last() {
        probes.push(last);
    }
    for probe in probes {
        for ((support, seed), nappe) in supports.into_iter().zip(&mut seeds).zip(&mut nappes) {
            let Some(foot) = project(ctx, support, probe, seed, nappe)? else {
                return Ok(None);
            };
            worst = worst.max(foot.distance(probe));
        }
    }
    Ok(Some(worst))
}

#[cfg(test)]
mod tests;
