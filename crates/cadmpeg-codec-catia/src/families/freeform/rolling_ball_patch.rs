// SPDX-License-Identifier: Apache-2.0
//! Bounded polynomial approximation of a native rolling-ball face carrier.

use super::bezier::{quintic_poles, segment_knots, BezierPatch};
use super::interval_parameter;
use super::parameter_cache::memoize;

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::{self, admission::EvaluationAdmission};
use cadmpeg_ir::geometry::nurbs::bezier::value;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point3;

use crate::wire::records::{ConsolidatedFamily, ConsolidatedRecord};

const HOLDOUT_STEPS: u8 = 20;
// resource-cap: MAX_FIT_ERROR_MM = N
const MAX_FIT_ERROR_MM: f64 = 0.001;
const LOOP_CLOSURE_MM: f64 = 0.001;
const LOOP_ORIENTATION_SAMPLES: usize = 40;
const MIN_LOOP_UV_AREA: f64 = 1.0e-10;
// resource-cap: MAX_PCURVE_CANDIDATES = 4
const MAX_PCURVE_CANDIDATES: usize = 256;
// resource-cap: MAX_CHART_ENDPOINT_SLACK = N
const MAX_CHART_ENDPOINT_SLACK: f64 = 0.00001;
const EDGE_DEGREE: usize = 5;
const EDGE_HOLDOUT_STEPS: usize = 20;
pub(in crate::families) const PROFILE_FIT_TOLERANCE_MM: f64 = 0.00015;
const PROFILE_FALLBACK_TOLERANCE_MM: f64 = 0.001;
const PROFILE_CHECK_STEPS: u8 = 64;
// resource-cap: MAX_EDGE_ERROR_MM = N
const MAX_EDGE_ERROR_MM: f64 = 0.001;
// resource-cap: MAX_EDGE_SPLIT_DEPTH = 4
const MAX_EDGE_SPLIT_DEPTH: usize = 12;
// resource-cap: MAX_EDGE_SPANS = 4
const MAX_EDGE_SPANS: usize = 128;

fn surface_evaluator<'a>(
    ir: &'a CadIr,
    carrier: &'a SurfaceGeometry,
) -> impl Fn(f64, f64) -> Option<[f64; 3]> + 'a {
    let index = ModelIndex::new_model_only(ir);
    move |u, v| {
        let point = eval::model_surface_point(EvaluationAdmission::Standard, &index, carrier, u, v)
            .ok()?
            .get();
        Some([point.x, point.y, point.z])
    }
}

#[derive(Clone)]
pub(super) struct ClosedPcurve {
    pub(super) pos: usize,
    pub(super) geometry: PcurveGeometry,
    pub(super) range: [f64; 2],
    endpoints: [([f64; 2], [f64; 3]); 2],
}

pub(super) struct ClosedPatch {
    pub(super) u_range: [f64; 2],
    pub(super) v_range: [f64; 2],
    pub(super) edges: [ClosedPcurve; 2],
}

impl ClosedPatch {
    pub(super) fn shared_vertices(&self) -> Option<([Point3; 2], bool)> {
        let first = &self.edges[0].endpoints;
        let second = &self.edges[1].endpoints;
        let same_order = endpoint_relation([first[0].1, first[1].1], [second[0].1, second[1].1])?;
        Some((
            first.map(|(_, position)| Point3::new(position[0], position[1], position[2])),
            same_order,
        ))
    }

    pub(super) fn loop_is_forward(&self, same_order: bool) -> Option<bool> {
        let mut points = Vec::new();
        for (index, edge) in self.edges.iter().enumerate() {
            for step in 0..LOOP_ORIENTATION_SAMPLES {
                let fraction = f64_from_index(step)? / f64_from_index(LOOP_ORIENTATION_SAMPLES)?;
                let fraction = if index == 1 && same_order {
                    1.0 - fraction
                } else {
                    fraction
                };
                let parameter = edge.range[0] + (edge.range[1] - edge.range[0]) * fraction;
                let uv = eval::decode::pcurve_uv(
                    EvaluationAdmission::Standard,
                    &edge.geometry,
                    parameter,
                )
                .ok()?
                .get();
                points.push([uv.u, uv.v]);
            }
        }
        let area_twice = points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .take(points.len())
            .map(|(first, second)| first[0] * second[1] - second[0] * first[1])
            .sum::<f64>();
        (area_twice.is_finite() && area_twice.abs() > 2.0 * MIN_LOOP_UV_AREA)
            .then_some(area_twice > 0.0)
    }
}

fn endpoint_relation(first: [[f64; 3]; 2], second: [[f64; 3]; 2]) -> Option<bool> {
    let distance = |left: &[f64; 3], right: &[f64; 3]| {
        (0..3)
            .map(|axis| (left[axis] - right[axis]).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    let same = distance(&first[0], &second[0]).max(distance(&first[1], &second[1]));
    let opposite = distance(&first[0], &second[1]).max(distance(&first[1], &second[0]));
    (same.min(opposite) < LOOP_CLOSURE_MM).then_some(same <= opposite)
}

fn chart_v(value: f64, bounds: Option<[f64; 2]>) -> Option<f64> {
    if !value.is_finite() {
        return None;
    }
    let Some([lower, upper]) = bounds else {
        return Some(value);
    };
    if value < lower - MAX_CHART_ENDPOINT_SLACK || value > upper + MAX_CHART_ENDPOINT_SLACK {
        return None;
    }
    Some(value.clamp(lower, upper))
}

pub(super) fn fit(
    ir: &CadIr,
    carrier: &SurfaceGeometry,
    u_range: [f64; 2],
    v_range: [f64; 2],
) -> Option<NurbsSurface> {
    if !u_range
        .iter()
        .chain(v_range.iter())
        .all(|value| value.is_finite())
        || u_range[0] >= u_range[1]
        || v_range[0] >= v_range[1]
    {
        return None;
    }
    let evaluate = &surface_evaluator(ir, carrier);
    let row = |step: u8, steps: u8| {
        let u = interval_parameter(u_range, f64::from(step) / f64::from(steps));
        move |v| evaluate(u, v).map(Point3::from)
    };
    let rows = [row(0, 3), row(1, 3), row(2, 3), row(3, 3)];
    let patch = BezierPatch::through(&rows, v_range, quintic_poles)?;
    for i in 0..=HOLDOUT_STEPS {
        let row = row(i, HOLDOUT_STEPS);
        for j in 0..=HOLDOUT_STEPS {
            let [s, t] = [i, j].map(|step| f64::from(step) / f64::from(HOLDOUT_STEPS));
            let error = row(interval_parameter(v_range, t))?.distance(patch.point(s, t));
            if !error.is_finite() || error > MAX_FIT_ERROR_MM {
                return None;
            }
        }
    }
    let rows = patch.0.map(|row| row.map(Point3::from).to_vec()).to_vec();
    NurbsSurface::new(
        NurbsSurfaceAxis::new(3, segment_knots(&u_range, 3), false),
        NurbsSurfaceAxis::new(5, segment_knots(&v_range, 5), false),
        NurbsPoleGrid::Polynomial { rows },
        false,
    )
    .ok()
}

pub(super) fn fit_edge(
    ir: &CadIr,
    carrier: &SurfaceGeometry,
    edge: &ClosedPcurve,
    v_bounds: Option<[f64; 2]>,
) -> Option<NurbsCurve> {
    let evaluate = surface_evaluator(ir, carrier);
    fit_lifted_edge(edge.range, |parameter: f64| {
        let uv = eval::decode::pcurve_uv(EvaluationAdmission::Standard, &edge.geometry, parameter)
            .ok()?
            .get();
        let chart_v = chart_v(uv.v, v_bounds)?;
        evaluate(uv.u, chart_v)
    })
}

pub(super) fn fit_lifted_edge(
    range: [f64; 2],
    evaluate: impl Fn(f64) -> Option<[f64; 3]>,
) -> Option<NurbsCurve> {
    fit_edge_with_error(range, evaluate, MAX_EDGE_ERROR_MM)
}

pub(super) fn pcurve_seed_knots(pcurve: &cadmpeg_ir::geometry::pcurve::PcurveGeometry) -> &[f64] {
    match pcurve {
        cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } => nurbs.knots().as_slice(),
        _ => &[],
    }
}

pub(crate) fn fit_edge_with_error(
    range: [f64; 2],
    evaluate: impl Fn(f64) -> Option<[f64; 3]>,
    tolerance: f64,
) -> Option<NurbsCurve> {
    fit_edge_with_error_seeded(range, &[], evaluate, tolerance)
}

pub(crate) fn fit_refusable_edge<E>(
    range: [f64; 2],
    seed_knots: &[f64],
    evaluate: impl Fn(f64) -> Result<Option<[f64; 3]>, E>,
    tolerance: f64,
) -> Result<Option<NurbsCurve>, E> {
    let refusal = std::cell::OnceCell::new();
    let curve = fit_edge_with_error_seeded(
        range,
        seed_knots,
        |t| {
            if refusal.get().is_some() {
                return None;
            }
            evaluate(t).unwrap_or_else(|error| {
                refusal.get_or_init(|| error);
                None
            })
        },
        tolerance,
    );
    refusal.into_inner().map_or(Ok(curve), Err)
}

pub(in crate::families) fn fit_profile<E>(
    range: [f64; 2],
    evaluate: impl Fn(f64) -> Result<Option<[f64; 3]>, E>,
    tolerance: f64,
) -> Result<Option<(NurbsCurve, f64)>, E> {
    let fine = fit_refusable_edge(range, &[], &evaluate, tolerance)?;
    let Some(curve) = (match fine {
        Some(curve) => Some(curve),
        None => fit_refusable_edge(range, &[], &evaluate, PROFILE_FALLBACK_TOLERANCE_MM)?,
    }) else {
        return Ok(None);
    };
    let mut largest = 0.0_f64;
    for step in 0..=PROFILE_CHECK_STEPS {
        let t = interval_parameter(range, f64::from(step) / f64::from(PROFILE_CHECK_STEPS));
        let Some(target) = evaluate(t)? else {
            return Ok(None);
        };
        let Ok(point) =
            eval::decode::nurbs_curve_point_at(EvaluationAdmission::Standard, &curve, t)
        else {
            return Ok(None);
        };
        largest = largest.max(point.get().distance(target.into()));
    }
    Ok(Some((curve, largest)))
}

pub(super) fn fit_edge_with_error_seeded(
    range: [f64; 2],
    seed_knots: &[f64],
    evaluate: impl Fn(f64) -> Option<[f64; 3]>,
    tolerance: f64,
) -> Option<NurbsCurve> {
    let initial_spans = seeded_initial_spans(range, seed_knots)?;
    let (knots, poles) = fit_bezier_lanes_seeded(&initial_spans, evaluate, tolerance)?;
    let points = poles
        .into_iter()
        .map(|[x, y, z]| Point3::new(x, y, z))
        .collect();
    NurbsCurve::from_lanes(u32::try_from(EDGE_DEGREE).ok()?, knots, points, None, false).ok()
}

fn seeded_initial_spans([lo, hi]: [f64; 2], seed_knots: &[f64]) -> Option<Vec<[f64; 2]>> {
    if !lo.is_finite() || !hi.is_finite() || lo >= hi {
        return None;
    }
    let mut interior = Vec::new();
    let mut cursor = lo;
    for &knot in seed_knots {
        if knot.is_finite() && knot > cursor && knot < hi {
            interior.push(knot);
            cursor = knot;
        }
    }
    let step = if interior.len() >= MAX_EDGE_SPANS {
        let max_interior = (MAX_EDGE_SPANS / 2).max(1);
        interior.len().div_ceil(max_interior)
    } else {
        1
    };
    let mut spans = Vec::new();
    let mut span_start = lo;
    for &knot in interior.iter().step_by(step) {
        spans.push([span_start, knot]);
        span_start = knot;
    }
    spans.push([span_start, hi]);
    Some(spans)
}

pub(super) fn fit_bezier_lanes<const N: usize>(
    range: [f64; 2],
    evaluate: impl Fn(f64) -> Option<[f64; N]>,
    tolerance: f64,
) -> Option<(Vec<f64>, Vec<[f64; N]>)> {
    fit_bezier_lanes_seeded(&[range], evaluate, tolerance)
}

fn fit_bezier_lanes_seeded<const N: usize>(
    initial_spans: &[[f64; 2]],
    evaluate: impl Fn(f64) -> Option<[f64; N]>,
    tolerance: f64,
) -> Option<(Vec<f64>, Vec<[f64; N]>)> {
    let evaluate = memoize(evaluate);
    let mut spans = initial_spans
        .iter()
        .map(|&span| (span, None))
        .collect::<Vec<(_, Option<[[f64; N]; EDGE_DEGREE + 1]>)>>();
    for depth in 0..=MAX_EDGE_SPLIT_DEPTH {
        let mut next = Vec::new();
        let mut split = false;
        for &([lower, upper], settled) in &spans {
            if settled.is_some() {
                next.push(([lower, upper], settled));
                continue;
            }
            let mut points = [[0.0; N]; EDGE_DEGREE + 1];
            for (index, point) in points.iter_mut().enumerate() {
                let fraction = f64_from_index(index)? / f64_from_index(EDGE_DEGREE)?;
                *point = evaluate(interval_parameter([lower, upper], fraction))?;
            }
            let poles = quintic_poles(points);
            let mut maximum_error = 0.0_f64;
            for index in 0..=EDGE_HOLDOUT_STEPS {
                let fraction = f64_from_index(index)? / f64_from_index(EDGE_HOLDOUT_STEPS)?;
                let actual = evaluate(interval_parameter([lower, upper], fraction))?;
                let predicted = value(&poles, fraction);
                let error = actual
                    .iter()
                    .zip(predicted)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f64>()
                    .sqrt();
                maximum_error = maximum_error.max(error);
                if maximum_error > tolerance {
                    break;
                }
            }
            if !maximum_error.is_finite() {
                return None;
            }
            if maximum_error > tolerance {
                if depth == MAX_EDGE_SPLIT_DEPTH || spans.len() >= MAX_EDGE_SPANS {
                    return None;
                }
                let midpoint = lower + (upper - lower) * 0.5;
                next.push(([lower, midpoint], None));
                next.push(([midpoint, upper], None));
                split = true;
            } else {
                next.push(([lower, upper], Some(poles)));
            }
        }
        if !split {
            let mut breaks = vec![next.first()?.0[0]];
            let mut controls = Vec::new();
            for ([_, upper], poles) in next {
                let shared = usize::from(!controls.is_empty());
                controls.extend(poles?.into_iter().skip(shared));
                breaks.push(upper);
            }
            let knots = segment_knots(&breaks, EDGE_DEGREE);
            return Some((knots, controls));
        }
        if next.len() > MAX_EDGE_SPANS {
            return None;
        }
        spans = next;
    }
    None
}

pub(super) fn closed_patch(
    ir: &CadIr,
    carrier: &SurfaceGeometry,
    data: &[u8],
    records: &[ConsolidatedRecord],
    source_index: usize,
    v_bounds: Option<[f64; 2]>,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<ClosedPatch> {
    let evaluate = surface_evaluator(ir, carrier);
    let mut candidates = Vec::new();
    let source_records = records
        .iter()
        .filter(|record| record.source_index() == source_index)
        .cloned()
        .collect::<Vec<_>>();
    for family in [ConsolidatedFamily::A, ConsolidatedFamily::B] {
        for pcurve in
            crate::wire::records::family_pcurves_from_records(data, &source_records, family)
        {
            let candidate = (|| {
                let (knots, points, first, second) = pcurve.native_lanes();
                let knots = knots
                    .into_iter()
                    .map(cadmpeg_ir::scalar::FiniteReal::get)
                    .collect::<Vec<_>>();
                let points = points
                    .into_iter()
                    .map(cadmpeg_ir::units::FiniteVector::get)
                    .collect::<Vec<_>>();
                let first = first
                    .into_iter()
                    .map(cadmpeg_ir::units::FiniteVector::get)
                    .collect::<Vec<_>>();
                let second = second
                    .into_iter()
                    .map(cadmpeg_ir::units::FiniteVector::get)
                    .collect::<Vec<_>>();
                let geometry = crate::assemble::quintic_jet_pcurve(
                    crate::wire::records::ConsolidatedPcurve::DEGREE,
                    &knots,
                    &points,
                    (&first, &second),
                    refusal,
                    pcurve.pos,
                )?;
                let endpoints = pcurve.range.endpoints();
                let mut lifted = Vec::new();
                for parameter in endpoints {
                    let uv = eval::decode::pcurve_uv(
                        EvaluationAdmission::Standard,
                        &geometry,
                        parameter,
                    )
                    .ok()?
                    .get();
                    let chart_v = chart_v(uv.v, v_bounds)?;
                    let point = evaluate(uv.u, chart_v)?;
                    lifted.push(([uv.u, chart_v], point));
                }
                Some(ClosedPcurve {
                    pos: pcurve.pos,
                    geometry,
                    range: endpoints,
                    endpoints: lifted.try_into().ok()?,
                })
            })();
            if let Some(pcurve) = candidate {
                candidates.push(pcurve);
                if candidates.len() > MAX_PCURVE_CANDIDATES {
                    return None;
                }
            }
        }
    }
    let mut closed = Vec::new();
    for (index, first) in candidates.iter().enumerate() {
        for second in candidates.iter().skip(index + 1) {
            let distance = |left: &[f64; 3], right: &[f64; 3]| {
                (0..3)
                    .map(|axis| (left[axis] - right[axis]).powi(2))
                    .sum::<f64>()
                    .sqrt()
            };
            let same = distance(&first.endpoints[0].1, &second.endpoints[0].1)
                .max(distance(&first.endpoints[1].1, &second.endpoints[1].1));
            let opposite = distance(&first.endpoints[0].1, &second.endpoints[1].1)
                .max(distance(&first.endpoints[1].1, &second.endpoints[0].1));
            if same.min(opposite) < LOOP_CLOSURE_MM {
                let u = first
                    .endpoints
                    .iter()
                    .chain(&second.endpoints)
                    .map(|row| row.0[0])
                    .collect::<Vec<_>>();
                let v = first
                    .endpoints
                    .iter()
                    .chain(&second.endpoints)
                    .map(|row| row.0[1])
                    .collect::<Vec<_>>();
                closed.push(ClosedPatch {
                    u_range: [
                        u.iter().copied().fold(f64::INFINITY, f64::min),
                        u.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                    ],
                    v_range: [
                        v.iter().copied().fold(f64::INFINITY, f64::min),
                        v.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                    ],
                    edges: [first.clone(), second.clone()],
                });
            }
        }
    }
    (closed.len() == 1).then(|| closed.remove(0))
}

#[cfg(test)]
mod tests {
    #[test]
    fn lifted_edge_shares_its_adaptive_span_endpoints() {
        use super::{
            eval, fit_lifted_edge, EvaluationAdmission, Point3, EDGE_DEGREE, MAX_EDGE_ERROR_MM,
        };
        let evaluate = |t: f64| Some([t, t.sin(), 0.0]);
        let curve = fit_lifted_edge([0.0, 8.0], evaluate).expect("valid fixture geometry");
        let runs = curve.knots().chunk_by(|a, b| a == b).collect::<Vec<_>>();
        assert!(runs.len() > 2, "the test curve must require subdivision");
        for run in &runs[1..runs.len() - 1] {
            assert_eq!(run.len(), EDGE_DEGREE);
            let t = run[0];
            let at = eval::decode::nurbs_curve_point_at(EvaluationAdmission::Standard, &curve, t)
                .expect("valid fixture geometry")
                .get();
            assert!(at.distance(Point3::new(t, t.sin(), 0.0)) <= MAX_EDGE_ERROR_MM);
        }
    }
}
