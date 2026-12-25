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
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point3;

use crate::wire::records::{ConsolidatedFamily, ConsolidatedRecord};

const HOLDOUT_STEPS: u8 = 20;
// resource-cap: MAX_FIT_ERROR_MM = N
const MAX_FIT_ERROR_MM: f64 = 0.001;
const MIN_PIVOT: f64 = 1.0e-12;
const LOOP_CLOSURE_MM: f64 = 0.001;
const LOOP_ORIENTATION_SAMPLES: usize = 40;
const MIN_LOOP_UV_AREA: f64 = 1.0e-10;
// resource-cap: MAX_PCURVE_CANDIDATES = 4
const MAX_PCURVE_CANDIDATES: usize = 256;
// resource-cap: MAX_CHART_ENDPOINT_SLACK = N
const MAX_CHART_ENDPOINT_SLACK: f64 = 0.00001;
const EDGE_DEGREE: usize = 5;
const EDGE_HOLDOUT_STEPS: usize = 20;
/// Fine fit tolerance of the profile of a swept surface.
pub(in crate::families) const PROFILE_FIT_TOLERANCE_MM: f64 = 0.00015;
/// Fit tolerance of a profile that misses its fine tolerance.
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

fn solve_columns(matrix: &[Vec<f64>], values: &[Vec<f64>]) -> Option<Vec<Vec<f64>>> {
    let count = values.len();
    let columns = values.first()?.len();
    if matrix.len() != count
        || matrix.iter().any(|row| row.len() != count)
        || values.iter().any(|row| row.len() != columns)
    {
        return None;
    }
    let mut rows = matrix
        .iter()
        .zip(values)
        .map(|(row, value)| {
            let mut augmented = row.clone();
            augmented.extend(value);
            augmented
        })
        .collect::<Vec<_>>();
    for column in 0..count {
        let pivot = (column..count).max_by(|&left, &right| {
            rows[left][column]
                .abs()
                .total_cmp(&rows[right][column].abs())
        })?;
        if rows[pivot][column].abs() < MIN_PIVOT {
            return None;
        }
        rows.swap(column, pivot);
        let scale = rows[column][column];
        for value in &mut rows[column] {
            *value /= scale;
        }
        let (before, tail) = rows.split_at_mut(column);
        let (pivot_row, after) = tail.split_first_mut()?;
        for row in before.iter_mut().chain(after) {
            let factor = row[column];
            for (entry, pivot_entry) in row[column..].iter_mut().zip(&pivot_row[column..]) {
                *entry -= factor * pivot_entry;
            }
        }
    }
    Some(rows.into_iter().map(|row| row[count..].to_vec()).collect())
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

/// [`fit_edge_with_error_seeded`] for an evaluation that can refuse. The first
/// refusal is the result.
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

/// Fit the curve that a swept surface moves, with `tolerance` or else with
/// [`PROFILE_FALLBACK_TOLERANCE_MM`]. The second value is the largest distance
/// between the fit and `evaluate` at the check stations.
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
    // A split leaves the poles of the other spans as they are.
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

const RECTANGULAR_U_DEGREE: usize = 5;
const RECTANGULAR_V_DEGREE: usize = 5;
const RECTANGULAR_U_SPANS: usize = 4;
const RECTANGULAR_V_SPANS: usize = 2;
// resource-cap: MAX_NATIVE_FIT_STATIONS = 4
const MAX_NATIVE_FIT_STATIONS: usize = 64;
const RECTANGULAR_V_POLES: usize = 9;
const RECTANGULAR_HOLDOUT_U: usize = 60;
const RECTANGULAR_HOLDOUT_V: usize = 30;
pub(super) struct FittedRectangularPatch {
    pub(super) surface: NurbsSurface,
    pub(super) max_curve: NurbsCurve,
    pub(super) upper_curve: NurbsCurve,
    pub(super) min_curve: NurbsCurve,
    pub(super) lower_curve: NurbsCurve,
}

/// The value at `t` of each of the `count` B-splines over `knots`.
fn basis_row(knots: &[f64], count: usize, t: f64) -> Option<Vec<f64>> {
    let basis = eval::SpanBasis::at(knots, count, t)?;
    let mut values = basis.values().peekable();
    Some(
        (0..count)
            .map(|index| {
                values
                    .next_if(|value| value.0 == index)
                    .map_or(0.0, |value| value.1)
            })
            .collect(),
    )
}

fn knot_vector(low: f64, high: f64, spans: usize) -> Option<Vec<f64>> {
    let mut knots = vec![low; 6];
    for i in 1..spans {
        let knot = low + (high - low) * (f64_from_index(i)?) / (f64_from_index(spans)?);
        knots.extend([knot; 3]);
    }
    knots.extend([high; 6]);
    Some(knots)
}

pub(super) fn fit_rectangular_patch(
    definition: &ProceduralSurfaceDefinition,
    [u_min, u_max]: [f64; 2],
) -> Option<FittedRectangularPatch> {
    let ProceduralSurfaceDefinition::RollingBallJet(stations) = definition else {
        return None;
    };
    let uniform = knot_vector(u_min, u_max, RECTANGULAR_U_SPANS)?;
    fit_patch_with_knots(definition, [u_min, u_max], uniform).or_else(|| {
        let interior = stations
            .stations()
            .iter()
            .map(|station| station.knot.get())
            .filter(|knot| *knot > u_min && *knot < u_max)
            .take(MAX_NATIVE_FIT_STATIONS + 1)
            .collect::<Vec<_>>();
        if interior.len() > MAX_NATIVE_FIT_STATIONS {
            return None;
        }
        let mut knots = Vec::new();
        knots.extend([u_min; 6]);
        for knot in interior {
            knots.extend([knot; 3]);
        }
        knots.extend([u_max; 6]);
        fit_patch_with_knots(definition, [u_min, u_max], knots)
    })
}

fn fit_patch_with_knots(
    definition: &ProceduralSurfaceDefinition,
    [u_min, u_max]: [f64; 2],
    ku: Vec<f64>,
) -> Option<FittedRectangularPatch> {
    let u_poles = ku.len().checked_sub(RECTANGULAR_U_DEGREE + 1)?;
    let eval_at = |u: f64, v: f64| -> Option<[f64; 3]> {
        let pt = eval::rolling_ball_jet_point(definition, u.clamp(u_min, u_max), v)
            .ok()?
            .get();
        Some([pt.x, pt.y, pt.z])
    };
    let kv = knot_vector(0.0, 1.0, RECTANGULAR_V_SPANS)?;
    let mut gu = Vec::with_capacity(u_poles);
    for i in 0..u_poles {
        let sum: f64 = ku[i + 1..=i + 5].iter().sum();
        gu.push(sum / 5.0);
    }
    let mut gv = Vec::with_capacity(RECTANGULAR_V_POLES);
    for j in 0..RECTANGULAR_V_POLES {
        let sum: f64 = kv[j + 1..=j + 5].iter().sum();
        gv.push(sum / 5.0);
    }
    let rows = |knots: &[f64], sites: &[f64]| {
        sites
            .iter()
            .map(|site| basis_row(knots, sites.len(), *site))
            .collect::<Option<Vec<_>>>()
    };
    let bu = rows(&ku, &gu)?;
    let bv = rows(&kv, &gv)?;
    let mut samples = (0..u_poles)
        .map(|_| [[0.0; 3]; RECTANGULAR_V_POLES])
        .collect::<Vec<_>>();
    for (i, u) in gu.iter().enumerate() {
        for (j, v) in gv.iter().enumerate() {
            samples[i][j] = eval_at(*u, *v)?;
        }
    }
    let values = samples
        .iter()
        .map(|row| row.iter().flatten().copied().collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let intermediate = solve_columns(&bu, &values)?;
    let values = (0..RECTANGULAR_V_POLES)
        .map(|j| {
            intermediate
                .iter()
                .flat_map(|row| row[3 * j..3 * j + 3].iter().copied())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let along_v = solve_columns(&bv, &values)?;
    let poles = (0..u_poles)
        .map(|i| {
            std::array::from_fn::<_, RECTANGULAR_V_POLES, _>(|j| {
                std::array::from_fn::<_, 3, _>(|axis| along_v[j][3 * i + axis])
            })
        })
        .collect::<Vec<_>>();
    let holdout_v = (0..=RECTANGULAR_HOLDOUT_V)
        .map(|j| {
            let v = f64_from_index(j)? / f64_from_index(RECTANGULAR_HOLDOUT_V)?;
            Some((v, basis_row(&kv, RECTANGULAR_V_POLES, v)?))
        })
        .collect::<Option<Vec<_>>>()?;
    for i in 0..=RECTANGULAR_HOLDOUT_U {
        let u = u_min
            + (u_max - u_min) * (f64_from_index(i)?) / (f64_from_index(RECTANGULAR_HOLDOUT_U)?);
        let u_weights = basis_row(&ku, u_poles, u)?;
        for (v, v_weights) in &holdout_v {
            let v = *v;
            let actual = eval_at(u, v)?;
            let mut fitted = [0.0; 3];
            for (r, uw) in u_weights.iter().enumerate() {
                for (c, vw) in v_weights.iter().enumerate() {
                    let w = uw * vw;
                    for axis in 0..3 {
                        fitted[axis] += w * poles[r][c][axis];
                    }
                }
            }
            let err = (0..3)
                .map(|axis| (actual[axis] - fitted[axis]).powi(2))
                .sum::<f64>()
                .sqrt();
            if !err.is_finite() || err > MAX_FIT_ERROR_MM {
                return None;
            }
        }
    }
    let max_points = (0..RECTANGULAR_V_POLES)
        .map(|j| {
            Point3::new(
                poles[u_poles - 1][j][0],
                poles[u_poles - 1][j][1],
                poles[u_poles - 1][j][2],
            )
        })
        .collect();
    let upper_points = (0..u_poles)
        .map(|i| Point3::new(poles[i][8][0], poles[i][8][1], poles[i][8][2]))
        .collect();
    let min_points = (0..RECTANGULAR_V_POLES)
        .map(|j| Point3::new(poles[0][j][0], poles[0][j][1], poles[0][j][2]))
        .collect();
    let lower_points = (0..u_poles)
        .map(|i| Point3::new(poles[i][0][0], poles[i][0][1], poles[i][0][2]))
        .collect();

    let max_curve = NurbsCurve::from_lanes(
        u32::try_from(RECTANGULAR_V_DEGREE).ok()?,
        kv.clone(),
        max_points,
        None,
        false,
    )
    .ok()?;
    let upper_curve = NurbsCurve::from_lanes(
        u32::try_from(RECTANGULAR_U_DEGREE).ok()?,
        ku.clone(),
        upper_points,
        None,
        false,
    )
    .ok()?;
    let min_curve = NurbsCurve::from_lanes(
        u32::try_from(RECTANGULAR_V_DEGREE).ok()?,
        kv.clone(),
        min_points,
        None,
        false,
    )
    .ok()?;
    let lower_curve = NurbsCurve::from_lanes(
        u32::try_from(RECTANGULAR_U_DEGREE).ok()?,
        ku.clone(),
        lower_points,
        None,
        false,
    )
    .ok()?;

    let surface_points = poles
        .iter()
        .map(|row| {
            row.iter()
                .map(|point| Point3::new(point[0], point[1], point[2]))
                .collect()
        })
        .collect();
    let surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(u32::try_from(RECTANGULAR_U_DEGREE).ok()?, ku, false),
        NurbsSurfaceAxis::new(u32::try_from(RECTANGULAR_V_DEGREE).ok()?, kv, false),
        NurbsPoleGrid::Polynomial {
            rows: surface_points,
        },
        false,
    )
    .ok()?;
    Some(FittedRectangularPatch {
        surface,
        max_curve,
        upper_curve,
        min_curve,
        lower_curve,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn simultaneous_coordinates_preserve_pivoted_solutions() {
        use super::solve_columns;
        let matrix = vec![
            vec![0.0, 2.0, 1.0],
            vec![1.0, -2.0, -3.0],
            vec![2.0, 3.0, 1.0],
        ];
        let values = vec![vec![1.0, -1.0], vec![-6.0, 7.0], vec![2.0, 3.5]];
        let expected = [[1.0, 2.0], [-1.0, 0.5], [3.0, -2.0]];
        let actual = solve_columns(&matrix, &values).expect("invertible system");
        for (actual, expected) in actual.iter().zip(expected) {
            for (&actual, expected) in actual.iter().zip(expected) {
                assert!((actual - expected).abs() < 1.0e-12);
            }
        }
        assert!(solve_columns(
            &[vec![1.0, 2.0], vec![2.0, 4.0]],
            &[vec![3.0, 6.0], vec![6.0, 12.0]]
        )
        .is_none());
        assert!(solve_columns(&matrix, &[vec![1.0], vec![2.0, 3.0], vec![4.0]]).is_none());
    }

    #[test]
    fn rectangular_patch_fits_a_range_that_ends_at_or_below_zero() {
        use cadmpeg_ir::geometry::blends::{
            RollingBallJetDerivative, RollingBallJetSite, RollingBallJetStation,
            RollingBallJetStations,
        };
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        use cadmpeg_ir::scalar::FiniteReal;
        use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

        let finite = |value| FiniteReal::new(value).expect("finite");
        let point = |x, y, z| FinitePoint3::new(Point3::new(x, y, z)).expect("finite");
        let derivative = |x| {
            let along = FiniteVector3::from_components(finite(x), finite(0.0), finite(0.0));
            RollingBallJetDerivative {
                first_limit: along,
                second_limit: along,
                center: along,
                angle: finite(0.0),
            }
        };
        for range in [[-1.0, 0.0], [-2.0, -1.0], [1.0, 2.0]] {
            let stations = range
                .map(|u| RollingBallJetStation {
                    knot: finite(u),
                    multiplicity: 6,
                    site: RollingBallJetSite {
                        first_limit: point(u, 1.0, 0.0),
                        second_limit: point(u, 0.0, 1.0),
                        center: point(u, 0.0, 0.0),
                        angle: finite(std::f64::consts::FRAC_PI_2),
                        first_derivative: derivative(1.0),
                        second_derivative: derivative(0.0),
                    },
                })
                .to_vec();
            let jet = RollingBallJetStations::from_parts(5, stations).expect("jet");
            let patch = super::fit_rectangular_patch(
                &ProceduralSurfaceDefinition::RollingBallJet(jet),
                range,
            )
            .expect("a straight quarter pipe fits");
            let end = patch.max_curve.control_points()[0];
            assert!(end.distance(Point3::new(range[1], 1.0, 0.0)) < 1.0e-9);
        }
    }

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

    use super::{endpoint_relation, fit};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Point3;

    fn surface(u_degree: u32, u_coordinates: &[f64]) -> SurfaceGeometry {
        let controls = u_coordinates
            .iter()
            .map(|coordinate| {
                vec![
                    Point3::new(*coordinate, 0.0, 0.0),
                    Point3::new(*coordinate, 1.0, 0.0),
                ]
            })
            .collect::<Vec<_>>();
        let nurbs = NurbsSurface::new(
            NurbsSurfaceAxis::new(
                u_degree,
                if u_degree == 3 {
                    vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]
                } else {
                    vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0]
                },
                false,
            ),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsPoleGrid::Polynomial { rows: controls },
            false,
        )
        .expect("synthetic surface");
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs))
    }

    #[test]
    fn bounded_patch_fit_accepts_cubic_and_rejects_quartic() {
        let ir = CadIr::empty();
        let cubic = surface(3, &[0.0, 0.0, 0.0, 1.0]);
        let quartic = surface(4, &[0.0, 0.0, 0.0, 0.0, 1.0]);
        assert!(fit(&ir, &cubic, [0.0, 1.0], [0.0, 1.0]).is_some());
        assert!(fit(&ir, &quartic, [0.0, 1.0], [0.0, 1.0]).is_none());
    }

    #[test]
    fn closed_edge_pair_has_two_endpoint_orders() {
        let first = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
        assert_eq!(endpoint_relation(first, first), Some(true));
        assert_eq!(endpoint_relation(first, [first[1], first[0]]), Some(false));
        assert_eq!(
            endpoint_relation(first, [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0]]),
            None
        );
    }
}
