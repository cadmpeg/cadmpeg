// SPDX-License-Identifier: Apache-2.0
//! Face boundaries: shared edge samples, and each loop as a polyline in the
//! parameter plane of its face.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;
use std::f64::consts::TAU;
use std::sync::Arc;

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::pcurve_uv;
use cadmpeg_ir::eval::edge_range::{
    conic_angle, forward_range, model_curve_period, seam_allowance, whole_range,
};
use cadmpeg_ir::eval::model_curve_point_by_id;
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::ids::{CurveId, EdgeId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::period::whole_periods;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::numeric::minimum::sampled_spans;
use cadmpeg_ir::topology::{Coedge, Edge, Sense};

use crate::count::{ceil_count, exceeds_limit};
use crate::plane::{distance, dot, mid3, sub, Uv};
use crate::refusal::Refusal;
use crate::surface::Carrier;

const SEEDS: usize = 8;
// resource-cap: MAX_SEEDS = N
const MAX_SEEDS: usize = 256;
const ZERO_AREA_RATIO: f64 = 1e-9;
// resource-cap: MAX_DEPTH = N
const MAX_DEPTH: u32 = 18;
// resource-cap: MAX_EDGE_SAMPLES = N
const MAX_EDGE_SAMPLES: usize = 1 << 17;
const EDGE_WORK: usize = 1 << 28;
/// Golden-section steps of a curve-parameter projection.
const NEAREST_STEPS: u32 = 100;
const NEAREST_SAMPLES: u32 = 64;
const PCURVE_MISMATCH: f64 = 1e-3;
const JUNCTION_POINT_RATIO: f64 = 1e-9;
const JUNCTION_GAP_RATIO: f64 = 1e-2;
const POLE_LINE_SAMPLES: u8 = 8;
const MEET_RATIO: f64 = 1e-7;
const POLE_LINE_SLOPE: f64 = 1e-3;
const RESEED_GAIN: f64 = 0.5;
const TURN_LENGTH_RATIO: f64 = 1e-6;

#[derive(Debug)]
pub(crate) struct EdgeSamples {
    pub(crate) params: Vec<f64>,
    pub(crate) points: Vec<Point3>,
    pub(crate) degenerate: bool,
    pub(crate) refinement_exhausted: bool,
}

pub(crate) type Sampled = Result<Arc<EdgeSamples>, Refusal>;

#[derive(Debug, Default)]
pub(crate) struct EdgeCache {
    edges: HashMap<String, Sampled, cadmpeg_ir::identity_hash::FastBuildHasher>,
}

impl EdgeCache {
    pub(crate) fn is_empty(&self) -> bool {
        self.edges.is_empty()
    }

    pub(crate) fn overlaps(&self, other: &Self) -> bool {
        other.edges.keys().any(|key| self.edges.contains_key(key))
    }

    pub(crate) fn extend(&mut self, other: Self) {
        self.edges.extend(other.edges);
    }

    pub(crate) fn get(&self, edge: &EdgeId) -> Option<&Sampled> {
        self.edges.get(edge.as_str())
    }

    pub(crate) fn insert(&mut self, edge: &EdgeId, sampled: Sampled) {
        self.edges.insert(edge.as_str().to_owned(), sampled);
    }
}

pub(crate) struct Sampler<'t, 'ir> {
    pub(crate) index: &'t ModelIndex<'ir>,
    pub(crate) work: &'t WorkBudget,
    pub(crate) admission: EvaluationAdmission<'t, 't>,
    pub(crate) chord: f64,
    pub(crate) angle: f64,
}

fn circle_radius(geometry: &SolvedCurveGeometry) -> Option<f64> {
    match geometry {
        SolvedCurveGeometry::Circle(c) => Some(c.radius().get()),
        SolvedCurveGeometry::Transformed(p) if p.transform().is_proper_rigid() => {
            circle_radius(p.basis())
        }
        _ => None,
    }
}

fn circle_segments(radius: f64, span: f64, chord: f64, angle: f64) -> Option<usize> {
    let slack = 1.0 + crate::count::SPLIT_RATIO;
    let sag_step = 2.0
        * (1.0 - chord * slack / radius)
            .clamp(-1.0, 1.0)
            .portable_acos();
    let step = sag_step.min(angle * slack).min(std::f64::consts::PI);
    let needed = span.abs() / step;
    let mut count = ceil_count(span.abs() / (TAU / 8.0))?.clamp(1, MAX_SEEDS);
    while f64_from_index(count)? < needed {
        count = count.checked_mul(2)?;
        if count >= MAX_EDGE_SAMPLES {
            return None;
        }
    }
    Some(count.max(2))
}

fn basis(geometry: &SolvedCurveGeometry) -> &SolvedCurveGeometry {
    match geometry {
        SolvedCurveGeometry::Transformed(placed) => basis(placed.basis()),
        other => other,
    }
}

pub(crate) fn samples<'t>(
    index: &'t ModelIndex<'_>,
    admission: EvaluationAdmission<'t, 't>,
    chord: f64,
    angle: f64,
    edge: &Edge,
) -> Sampled {
    let work = WorkBudget::new(EDGE_WORK);
    Sampler {
        index,
        work: &work,
        admission,
        chord,
        angle,
    }
    .sample_edge(edge)
}

impl Sampler<'_, '_> {
    pub(crate) fn curve_point(&self, curve: &CurveId, t: f64) -> Result<Option<Point3>, Refusal> {
        crate::eval_in_slice(self.admission, self.work, |admission| {
            model_curve_point_by_id(admission, self.index, curve, t)
        })
        .map(|point| point.map(cadmpeg_ir::scalar::FinitePoint3::get))
    }

    fn vertex_point(&self, vertex: &cadmpeg_ir::ids::VertexId) -> Result<Point3, Refusal> {
        let vertex = self
            .index
            .vertices(vertex.as_str(), StandardIndex)
            .ok_or_else(|| Refusal::new(format!("the vertex {vertex} is not in the model")))?;
        let point = self
            .index
            .points(vertex.point.as_str(), StandardIndex)
            .ok_or_else(|| {
                Refusal::new(format!("the point {} is not in the model", vertex.point))
            })?;
        Ok(point.position().get())
    }

    fn edge_reach(&self, edge: &Edge, vertex: &cadmpeg_ir::ids::VertexId) -> f64 {
        [
            edge.tolerance.map(|tolerance| tolerance.magnitude().get()),
            self.index
                .vertices(vertex.as_str(), StandardIndex)
                .and_then(|vertex| vertex.tolerance)
                .map(|tolerance| tolerance.magnitude().get()),
        ]
        .into_iter()
        .flatten()
        .fold(self.chord, f64::max)
    }

    fn nearest(
        &self,
        curve: &CurveId,
        point: Point3,
        domain: [f64; 2],
    ) -> Result<Option<(f64, f64)>, Refusal> {
        let gap = |t: f64| -> Result<f64, Refusal> {
            let on = self.curve_point(curve, t)?;
            Ok(on.map_or(f64::INFINITY, |on| distance(on, point)))
        };
        let (knots, samples) = match self
            .index
            .curves(curve.as_str(), StandardIndex)
            .and_then(|carrier| carrier.geometry.solved())
        {
            Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
                (nurbs.knots().as_slice(), NEAREST_SAMPLES / 4)
            }
            _ => (&[][..], NEAREST_SAMPLES),
        };
        let nearest = sampled_spans(domain, knots, samples, NEAREST_STEPS, 0.0, gap)?;
        Ok(nearest.map(|nearest| (nearest.parameter, nearest.value)))
    }

    fn range(&self, edge: &Edge, curve: &CurveId) -> Result<[f64; 2], Refusal> {
        if let Some(range) = edge.param_range() {
            return Ok(range.get());
        }
        let carrier = self.index.curves(curve.as_str(), StandardIndex);
        let geometry = carrier.and_then(|carrier| carrier.geometry.solved());
        let whole = || {
            carrier
                .and_then(|carrier| whole_range(self.index, carrier))
                .ok_or_else(|| Refusal::new(format!("the edge {} has no parameter range", edge.id)))
        };
        let Some(ends) = &edge.ends else {
            return whole();
        };
        let start = self.vertex_point(&ends.start)?;
        let end = self.vertex_point(&ends.end)?;
        let off =
            |place: &str| Refusal::new(format!("the edge {} {place} is off its curve", edge.id));
        if let Some(SolvedCurveGeometry::Line(line)) = geometry {
            let origin = line.origin().get();
            let direction = cadmpeg_ir::math::Vector3::from(line.direction());
            let along = |point: Point3, vertex: &cadmpeg_ir::ids::VertexId, place: &str| {
                let t = dot(sub(point, origin), direction);
                let on = Point3::new(
                    origin.x + direction.x * t,
                    origin.y + direction.y * t,
                    origin.z + direction.z * t,
                );
                (distance(on, point) <= self.edge_reach(edge, vertex))
                    .then_some(t)
                    .ok_or_else(|| off(place))
            };
            return Ok([
                along(start, &ends.start, "start")?,
                along(end, &ends.end, "end")?,
            ]);
        }
        let domain = whole()?;
        let period = model_curve_period(self.index, curve);
        let closed = ends.start == ends.end;
        if closed && period.is_none() {
            let reach = self.edge_reach(edge, &ends.start);
            let at_start = self
                .curve_point(curve, domain[0])?
                .is_some_and(|on| distance(on, start) <= reach);
            let on_curve = at_start
                || self
                    .nearest(curve, start, domain)?
                    .is_some_and(|(_, gap)| gap <= reach);
            if !on_curve {
                return Err(off("start"));
            }
            return Ok(domain);
        }
        let conic = geometry.filter(|_| {
            self.index
                .procedural_curves_for_curve(curve.as_str(), StandardIndex)
                .is_none()
        });
        let parameter = |point: Point3,
                         vertex: &cadmpeg_ir::ids::VertexId,
                         place: &str|
         -> Result<f64, Refusal> {
            let found = match conic.and_then(|conic| conic_angle(conic, point)) {
                Some(angle) => self
                    .curve_point(curve, angle)?
                    .map(|on| (angle, distance(on, point))),
                None => self.nearest(curve, point, domain)?,
            };
            match found {
                Some((t, gap)) if gap <= self.edge_reach(edge, vertex) => Ok(t),
                _ => Err(off(place)),
            }
        };
        let first = parameter(start, &ends.start, "start")?;
        let last = if closed {
            first
        } else {
            parameter(end, &ends.end, "end")?
        };
        Ok(period
            .and_then(|period| forward_range([first, last], period, seam_allowance(period)))
            .unwrap_or([first, last]))
    }

    pub(crate) fn edge(&self, cache: &EdgeCache, edge: &Edge) -> Sampled {
        match cache.edges.get(edge.id.as_str()) {
            Some(sampled) => sampled.clone(),
            None => samples(self.index, self.admission, self.chord, self.angle, edge),
        }
    }

    fn sample_edge(&self, edge: &Edge) -> Sampled {
        let samples = match (edge.curve(), &edge.ends) {
            (None, Some(ends)) => EdgeSamples {
                params: Vec::new(),
                points: vec![
                    self.vertex_point(&ends.start)?,
                    self.vertex_point(&ends.end)?,
                ],
                degenerate: true,
                refinement_exhausted: false,
            },
            (None, None) => {
                return Err(Refusal::new(format!(
                    "the edge {} has neither a curve nor a vertex",
                    edge.id
                )));
            }
            (Some(curve), Some(ends))
                if ends.start == ends.end
                    && edge.param_range().is_none()
                    && self.is_point_at(curve, edge, &ends.start)? =>
            {
                let vertex = self.vertex_point(&ends.start)?;
                EdgeSamples {
                    params: Vec::new(),
                    points: vec![vertex, vertex],
                    degenerate: true,
                    refinement_exhausted: false,
                }
            }
            (Some(curve), Some(ends)) => self.sample(
                edge,
                curve,
                self.vertex_point(&ends.start)?,
                self.vertex_point(&ends.end)?,
            )?,
            (Some(curve), None) => {
                let [low, _] = self.range(edge, curve)?;
                let seam = self.curve_point(curve, low)?.ok_or_else(|| {
                    Refusal::new(format!(
                        "the curve of edge {} has no point at {low}",
                        edge.id
                    ))
                })?;
                self.sample(edge, curve, seam, seam)?
            }
        };
        Ok(Arc::new(samples))
    }

    fn is_point_at(
        &self,
        curve: &CurveId,
        edge: &Edge,
        vertex: &cadmpeg_ir::ids::VertexId,
    ) -> Result<bool, Refusal> {
        let Some(point) = self
            .index
            .curves(curve.as_str(), StandardIndex)
            .and_then(|curve| curve.geometry.solved()?.single_point())
        else {
            return Ok(false);
        };
        let at = self.vertex_point(vertex)?;
        Ok(distance(point, at) <= self.edge_reach(edge, vertex))
    }

    pub(super) fn bisect<F>(
        &self,
        point: &F,
        (t0, a): (f64, Point3),
        (t1, b): (f64, Point3),
        depth: u32,
        out: (&mut Vec<f64>, &mut Vec<Point3>, &mut bool),
    ) -> Result<(), Refusal>
    where
        F: Fn(f64) -> Result<Point3, Refusal> + ?Sized,
    {
        let (params, points, exhausted) = out;
        let base_len = params.len();
        let (span_params, span_points) =
            cadmpeg_ir::numeric::halve::halve_spans(&[t0, t1], &[a, b], |span, total| {
                if base_len
                    .checked_add(total)
                    .and_then(|n| n.checked_sub(1))
                    .is_none_or(|n| n > MAX_EDGE_SAMPLES)
                {
                    return Ok(cadmpeg_ir::numeric::halve::Step::Accept);
                }
                let middle = f64::midpoint(span.start, span.end);
                let on = point(middle)?;
                let chord_mid = mid3(span.from, span.to);
                let sag = distance(on, chord_mid);
                let (first, second) = (sub(on, span.from), sub(span.to, on));
                let floor = TURN_LENGTH_RATIO * self.chord;
                let (a2, b2) = (dot(first, first), dot(second, second));
                let half = self.angle * (1.0 + crate::count::SPLIT_RATIO) / 2.0;
                let turned =
                    if a2 > floor * floor && b2 > floor * floor && half < std::f64::consts::PI {
                        let cosine = half.portable_cos();
                        let product = dot(first, second);
                        if cosine >= 0.0 {
                            product < 0.0 || product * product < cosine * cosine * a2 * b2
                        } else {
                            product < 0.0 && product * product > cosine * cosine * a2 * b2
                        }
                    } else {
                        false
                    };
                let exceeds = exceeds_limit(sag, self.chord) || turned;
                if depth.checked_add(span.depth).is_some_and(|d| d < MAX_DEPTH) && exceeds {
                    Ok::<_, Refusal>(cadmpeg_ir::numeric::halve::Step::Split {
                        middle_t: middle,
                        middle: on,
                    })
                } else {
                    *exhausted |= exceeds;
                    Ok(cadmpeg_ir::numeric::halve::Step::Accept)
                }
            })?;
        params.extend(span_params.into_iter().skip(1));
        points.extend(span_points.into_iter().skip(1));
        Ok(())
    }

    fn sample(
        &self,
        edge: &Edge,
        curve: &CurveId,
        start: Point3,
        end: Point3,
    ) -> Result<EdgeSamples, Refusal> {
        let [low, high] = self.range(edge, curve)?;
        let span = high - low;
        let point = |t: f64| -> Result<Point3, Refusal> {
            self.curve_point(curve, t)?.ok_or_else(|| {
                Refusal::new(format!("the curve of edge {} has no point at {t}", edge.id))
            })
        };
        let geometry = self
            .index
            .curves(curve.as_str(), StandardIndex)
            .and_then(|curve| curve.geometry.solved());
        if let Some(radius) = geometry.and_then(circle_radius) {
            let count = circle_segments(radius, span, self.chord, self.angle).ok_or_else(|| {
                Refusal::new(format!("the edge {} needs too many samples", edge.id))
            })?;
            let n =
                f64_from_index(count).ok_or_else(|| Refusal::new("too many circle segments"))?;
            let cap = count
                .checked_add(1)
                .ok_or_else(|| Refusal::new("too many circle segments"))?;
            let mut params = Vec::with_capacity(cap);
            let mut points = Vec::with_capacity(cap);
            params.push(low);
            points.push(start);
            let mut exhausted = false;
            for k in 1..=count {
                let to = if k == count {
                    high
                } else {
                    low + span * f64_from_index(k).unwrap_or_default() / n
                };
                let b = if k == count { end } else { point(to)? };
                if k == 1 || k == count {
                    let last = params
                        .len()
                        .checked_sub(1)
                        .ok_or_else(|| Refusal::new("empty edge sample list"))?;
                    self.bisect(
                        &point,
                        (params[last], points[last]),
                        (to, b),
                        0,
                        (&mut params, &mut points, &mut exhausted),
                    )?;
                } else {
                    params.push(to);
                    points.push(b);
                }
            }
            if params.len() > MAX_EDGE_SAMPLES {
                return Err(Refusal::new(format!(
                    "the edge {} needs too many samples",
                    edge.id
                )));
            }
            return Ok(EdgeSamples {
                params,
                points,
                degenerate: false,
                refinement_exhausted: exhausted,
            });
        }
        let seeds = match geometry.map(basis) {
            Some(SolvedCurveGeometry::Line(_)) => 1,
            Some(SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_)) => {
                ceil_count(span.abs() / (TAU / 8.0)).ok_or_else(|| {
                    Refusal::new(format!("the edge {} has an unbounded range", edge.id))
                })?
            }
            Some(SolvedCurveGeometry::Nurbs(nurbs)) => {
                let knots = nurbs.knots().as_slice();
                let spans = knots
                    .windows(2)
                    .filter(|pair| pair[0] < pair[1] && pair[0] < high && pair[1] > low)
                    .count();
                2_usize
                    .checked_mul(spans)
                    .ok_or_else(|| Refusal::new("too many NURBS edge seeds"))?
            }
            _ => SEEDS,
        }
        .clamp(1, MAX_SEEDS);
        let seeds_f = f64_from_index(seeds).ok_or_else(|| Refusal::new("too many edge seeds"))?;
        let mut params = vec![low];
        let mut points = vec![start];
        let mut exhausted = false;
        for seed in 0..seeds {
            let next_seed = seed
                .checked_add(1)
                .ok_or_else(|| Refusal::new("edge seed overflow"))?;
            let from = low + span * f64_from_index(seed).unwrap_or_default() / seeds_f;
            let to = low + span * f64_from_index(next_seed).unwrap_or_default() / seeds_f;
            let a = if seed == 0 { start } else { point(from)? };
            let b = if next_seed == seeds { end } else { point(to)? };
            self.bisect(
                &point,
                (from, a),
                (to, b),
                0,
                (&mut params, &mut points, &mut exhausted),
            )?;
            if params.len() > MAX_EDGE_SAMPLES {
                return Err(Refusal::new(format!(
                    "the edge {} needs too many samples",
                    edge.id
                )));
            }
        }
        if params.len() == 2 && !matches!(geometry.map(basis), Some(SolvedCurveGeometry::Line(_))) {
            let middle = low + span / 2.0;
            params.insert(1, middle);
            points.insert(1, point(middle)?);
        }
        Ok(EdgeSamples {
            params,
            points,
            degenerate: false,
            refinement_exhausted: exhausted,
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Traced<'ir> {
    pub(crate) coedge: &'ir Coedge,
    pub(crate) uv: Vec<Uv>,
    pub(crate) points: Vec<Point3>,
    pub(crate) params: Vec<f64>,
    pub(crate) degenerate: bool,
    pub(crate) from_pcurve: bool,
    pub(crate) refinement_exhausted: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct TracedLoop<'ir> {
    pub(crate) coedges: Vec<Traced<'ir>>,
    pub(crate) closure: Uv,
    pub(crate) closes_at_pole: bool,
}

fn directed(samples: &EdgeSamples, coedge: &Coedge) -> (Vec<f64>, Vec<Point3>) {
    let mut params = samples.params.clone();
    let mut points = samples.points.clone();
    if coedge.sense == Sense::Reversed {
        params.reverse();
        points.reverse();
    }
    (params, points)
}

pub(crate) fn trace<'ir>(
    sampler: &Sampler<'_, 'ir>,
    cache: &EdgeCache,
    carrier: &Carrier<'_, 'ir>,
    coedges: &[&'ir Coedge],
    left: bool,
) -> Result<TracedLoop<'ir>, Refusal> {
    let index = sampler.index;
    let mut traced = Vec::new();
    let mut previous: Option<Uv> = None;
    for coedge in coedges {
        let edge = index
            .edges(coedge.edge.as_str(), StandardIndex)
            .ok_or_else(|| Refusal::new(format!("the edge {} is not in the model", coedge.edge)))?;
        let samples = sampler.edge(cache, edge)?;
        let (params, points) = directed(&samples, coedge);
        let mut uv = pcurve_trace(sampler, carrier, coedge, &params, &points)?;
        let from_pcurve = uv.is_some();
        if uv.is_none() {
            uv = Some(invert_lane(carrier, &points, previous, &coedge.edge)?);
        }
        let uv = uv.unwrap_or_default();
        previous = uv.last().copied();
        traced.push(Traced {
            coedge,
            uv,
            points,
            params,
            degenerate: samples.degenerate,
            from_pcurve,
            refinement_exhausted: samples.refinement_exhausted,
        });
    }
    let end = traced.last().and_then(|last| last.uv.last()).copied();
    if let (true, Some(end), Some(first)) = (traced.len() > 1, end, traced.first()) {
        if !first.from_pcurve && !first.degenerate {
            const RESEED_GAP: f64 = 1e-6;
            let gap = widest_gap(carrier, &first.uv, &first.points)?;
            if gap > RESEED_GAP * carrier.size.max(1.0) {
                let again = invert_lane(carrier, &first.points, Some(end), &first.coedge.edge)?;
                if widest_gap(carrier, &again, &first.points)? < RESEED_GAIN * gap {
                    traced[0].uv = again;
                }
            }
        }
    }
    settle(carrier, &mut traced)?;
    let mut closure = closure_of(&traced);
    unwind_at_pole(carrier, &mut traced, closure)?;
    closure = closure_of(&traced);
    if closure == [0.0, 0.0] {
        open_at_pole(carrier, &mut traced, left)?;
    }
    closure = closure_of(&traced);
    let mut closes_at_pole = false;
    if closure != [0.0, 0.0] && pole_closure(carrier, &traced, closure, sampler.chord)? {
        if let Some(start) = regular_junction(carrier, &traced)? {
            traced.rotate_left(start);
            closure = closure_of(&traced);
        } else {
            closes_at_pole = true;
            closure = [0.0, 0.0];
            let polygon: Vec<Uv> = traced
                .iter()
                .flat_map(|coedge| coedge.uv.iter().copied())
                .collect();
            if (crate::plane::signed_area(&polygon) > 0.0) != left {
                shift_at_pole(carrier, &mut traced, left)?;
            }
        }
    }
    if closure != [0.0, 0.0] {
        if let Some(snapped) = junction_closure(&traced, closure, carrier.size, carrier.periods) {
            closure = snapped;
        }
    }
    span_degenerate(carrier, &mut traced)?;
    Ok(TracedLoop {
        coedges: traced,
        closure,
        closes_at_pole,
    })
}

fn invert_lane(
    carrier: &Carrier<'_, '_>,
    points: &[Point3],
    seed: Option<Uv>,
    edge: &EdgeId,
) -> Result<Vec<Uv>, Refusal> {
    let mut lane = Vec::with_capacity(points.len());
    let mut seed = seed;
    for point in points {
        let found = carrier.invert(*point, seed)?.ok_or_else(|| {
            Refusal::new(format!(
                "a sample of edge {edge} does not invert onto its face"
            ))
        })?;
        lane.push(found);
        seed = Some(found);
    }
    Ok(lane)
}

fn widest_gap(carrier: &Carrier<'_, '_>, uv: &[Uv], points: &[Point3]) -> Result<f64, Refusal> {
    let mut widest = 0.0_f64;
    for (at, point) in uv.iter().zip(points) {
        let gap = carrier
            .point(*at)?
            .map_or(f64::INFINITY, |on| distance(on, *point));
        widest = widest.max(gap);
    }
    Ok(widest)
}

fn junction_closure(
    traced: &[Traced<'_>],
    closure: Uv,
    size: f64,
    periods: [Option<f64>; 2],
) -> Option<Uv> {
    let first = traced.first().and_then(|first| first.points.first())?;
    let last = traced.last().and_then(|last| last.points.last())?;
    if distance(*first, *last) > JUNCTION_POINT_RATIO * size.max(1.0) {
        return None;
    }
    let mut extent = [0.0_f64; 2];
    for (axis, span) in extent.iter_mut().enumerate() {
        let values = traced
            .iter()
            .flat_map(|coedge| coedge.uv.iter().map(move |uv| uv[axis]));
        let (low, high) = values.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), value| {
            (low.min(value), high.max(value))
        });
        *span = high - low;
    }
    let mut snapped = [0.0; 2];
    for axis in 0..2 {
        if let Some(period) = periods[axis] {
            snapped[axis] = whole_periods(closure[axis], period);
        }
        let gap = closure[axis] - snapped[axis];
        let other = usize::from(axis == 0);
        if gap.abs() > JUNCTION_GAP_RATIO * extent[axis].max(extent[other]) {
            return None;
        }
    }
    Some(snapped)
}

fn regular_junction(
    carrier: &Carrier<'_, '_>,
    traced: &[Traced<'_>],
) -> Result<Option<usize>, Refusal> {
    for at in 1..traced.len() {
        let (Some(end), Some(start)) = (
            at.checked_sub(1)
                .and_then(|prev| traced[prev].uv.last().copied()),
            traced[at].uv.first().copied(),
        ) else {
            continue;
        };
        let scale = 1.0 + start[0].abs() + start[1].abs();
        if (end[0] - start[0]).abs().max((end[1] - start[1]).abs()) > MEET_RATIO * scale {
            continue;
        }
        if !carrier.singular(start, 0)? && !carrier.singular(start, 1)? {
            return Ok(Some(at));
        }
    }
    Ok(None)
}

fn pole_closure(
    carrier: &Carrier<'_, '_>,
    traced: &[Traced<'_>],
    closure: Uv,
    chord: f64,
) -> Result<bool, Refusal> {
    let (Some(first), Some(point)) = (
        traced.first().and_then(|first| first.uv.first()).copied(),
        traced
            .first()
            .and_then(|first| first.points.first())
            .copied(),
    ) else {
        return Ok(false);
    };
    if !along_one_parameter(closure) {
        return Ok(false);
    }
    for step in 1..POLE_LINE_SAMPLES {
        let fraction = f64::from(step) / f64::from(POLE_LINE_SAMPLES);
        let uv = [
            first[0] + closure[0] * fraction,
            first[1] + closure[1] * fraction,
        ];
        match carrier.point(uv)? {
            Some(on) if distance(on, point) <= chord => {}
            _ => return Ok(false),
        }
    }
    Ok(true)
}

fn along_one_parameter(displacement: Uv) -> bool {
    (0..2).any(|axis| {
        let other = usize::from(axis == 0);
        displacement[axis] != 0.0
            && displacement[other].abs() <= POLE_LINE_SLOPE * displacement[axis].abs()
    })
}

fn closure_of(traced: &[Traced<'_>]) -> Uv {
    let first = traced.first().and_then(|first| first.uv.first()).copied();
    let last = traced.last().and_then(|last| last.uv.last()).copied();
    match (first, last) {
        (Some(first), Some(last)) => [last[0] - first[0], last[1] - first[1]],
        _ => [0.0, 0.0],
    }
}

fn unwind_at_pole(
    carrier: &Carrier<'_, '_>,
    traced: &mut [Traced<'_>],
    closure: Uv,
) -> Result<(), Refusal> {
    for axis in 0..2 {
        let Some(period) = carrier.periods[axis] else {
            continue;
        };
        let turns = (closure[axis] / period).round();
        if turns == 0.0 {
            continue;
        }
        let mut pole = None;
        for (at, coedge) in traced.iter().enumerate().skip(1) {
            if let Some(junction) = coedge.uv.first() {
                if carrier.singular(*junction, axis)? {
                    pole = Some(at);
                    break;
                }
            }
        }
        let Some(pole) = pole else {
            continue;
        };
        for coedge in &mut traced[pole..] {
            for uv in &mut coedge.uv {
                uv[axis] -= turns * period;
            }
        }
    }
    Ok(())
}

fn open_at_pole(
    carrier: &Carrier<'_, '_>,
    traced: &mut [Traced<'_>],
    left: bool,
) -> Result<(), Refusal> {
    let polygon: Vec<Uv> = traced
        .iter()
        .flat_map(|coedge| coedge.uv.iter().copied())
        .collect();
    if bounded_area(&polygon).is_some() {
        return Ok(());
    }
    shift_at_pole(carrier, traced, left)
}

/// The signed area of `polygon`, `None` where it is zero to within rounding.
fn bounded_area(polygon: &[Uv]) -> Option<f64> {
    let extent = polygon
        .iter()
        .flat_map(|uv| uv.iter().map(|value| value.abs()))
        .fold(1.0, f64::max);
    let area = crate::plane::signed_area(polygon);
    (area.abs() > ZERO_AREA_RATIO * extent * extent).then_some(area)
}

fn shift_at_pole(
    carrier: &Carrier<'_, '_>,
    traced: &mut [Traced<'_>],
    left: bool,
) -> Result<(), Refusal> {
    for axis in 0..2 {
        let Some(period) = carrier.periods[axis] else {
            continue;
        };
        for at in 1..traced.len() {
            let Some(junction) = traced[at].uv.first().copied() else {
                continue;
            };
            if !carrier.singular(junction, axis)? {
                continue;
            }
            for sign in [1.0, -1.0] {
                let shifted: Vec<Uv> = traced
                    .iter()
                    .enumerate()
                    .flat_map(|(position, coedge)| {
                        coedge.uv.iter().map(move |uv| {
                            let mut uv = *uv;
                            if position >= at {
                                uv[axis] += sign * period;
                            }
                            uv
                        })
                    })
                    .collect();
                if bounded_area(&shifted).is_some_and(|area| (area > 0.0) == left) {
                    for coedge in &mut traced[at..] {
                        for uv in &mut coedge.uv {
                            uv[axis] += sign * period;
                        }
                    }
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

fn pcurve_trace(
    sampler: &Sampler<'_, '_>,
    carrier: &Carrier<'_, '_>,
    coedge: &Coedge,
    params: &[f64],
    points: &[Point3],
) -> Result<Option<Vec<Uv>>, Refusal> {
    let [use_] = coedge.pcurves.as_slice() else {
        return Ok(None);
    };
    let Some(pcurve) = sampler.index.pcurves(use_.pcurve.as_str(), StandardIndex) else {
        return Ok(None);
    };
    let (Some(first), Some(last)) = (params.first(), params.last()) else {
        return Ok(None);
    };
    let edge = [*first, *last];
    if let Some(range) = use_.parameter_range {
        return pcurve_image(sampler, carrier, pcurve, range.endpoints(), params, points);
    }
    if let Some(uv) = pcurve_image(sampler, carrier, pcurve, edge, params, points)? {
        return Ok(Some(uv));
    }
    // The range of the pcurve does not state which way the coedge runs.
    let Some([start, end]) = pcurve.stated_range_of(use_) else {
        return Ok(None);
    };
    for range in [[start, end], [end, start]] {
        if range == edge {
            continue;
        }
        if let Some(uv) = pcurve_image(sampler, carrier, pcurve, range, params, points)? {
            return Ok(Some(uv));
        }
    }
    Ok(None)
}

fn pcurve_image(
    sampler: &Sampler<'_, '_>,
    carrier: &Carrier<'_, '_>,
    pcurve: &Pcurve,
    range: [f64; 2],
    params: &[f64],
    points: &[Point3],
) -> Result<Option<Vec<Uv>>, Refusal> {
    let (Some(first), Some(last)) = (params.first(), params.last()) else {
        return Ok(None);
    };
    let span = last - first;
    let mut out = Vec::new();
    for (t, point) in params.iter().zip(points) {
        let fraction = if span == 0.0 { 0.0 } else { (t - first) / span };
        let s = range[0] + (range[1] - range[0]) * fraction;
        let uv = crate::eval_in_slice(sampler.admission, sampler.work, |admission| {
            pcurve_uv(admission, &pcurve.geometry, s)
        })?;
        let Some(uv) = uv else {
            return Ok(None);
        };
        let uv = [uv.get().u, uv.get().v];
        let Some(on) = carrier.point(uv)? else {
            return Ok(None);
        };
        if distance(on, *point) > PCURVE_MISMATCH * carrier.size.max(1.0) {
            return Ok(None);
        }
        out.push(uv);
    }
    Ok(Some(out))
}

fn settle(carrier: &Carrier<'_, '_>, traced: &mut [Traced<'_>]) -> Result<(), Refusal> {
    let mut singular: Vec<Vec<[bool; 2]>> = Vec::new();
    for coedge in traced.iter() {
        if !carrier.has_singularities() {
            singular.push(vec![[false; 2]; coedge.uv.len()]);
            continue;
        }
        let mut lane = Vec::new();
        for uv in &coedge.uv {
            lane.push([carrier.singular(*uv, 0)?, carrier.singular(*uv, 1)?]);
        }
        singular.push(lane);
    }
    let mut reference: [Option<f64>; 2] = [None, None];
    for (coedge, flags) in traced.iter_mut().zip(&singular) {
        for axis in 0..2 {
            if coedge.from_pcurve {
                let anchor = coedge
                    .uv
                    .iter()
                    .zip(flags)
                    .find(|(_, flag)| !flag[axis])
                    .map(|(uv, _)| uv[axis]);
                if let (Some(anchor), Some(reference)) = (anchor, reference[axis]) {
                    let moved = carrier.nearest_branch(axis, anchor, reference);
                    let shift = moved - anchor;
                    for uv in &mut coedge.uv {
                        uv[axis] += shift;
                    }
                }
                if let Some((uv, _)) = coedge
                    .uv
                    .iter()
                    .zip(flags)
                    .rev()
                    .find(|(_, flag)| !flag[axis])
                {
                    reference[axis] = Some(uv[axis]);
                }
                continue;
            }
            for (uv, flag) in coedge.uv.iter_mut().zip(flags) {
                if flag[axis] || coedge.degenerate {
                    continue;
                }
                if let Some(reference) = reference[axis] {
                    uv[axis] = carrier.nearest_branch(axis, uv[axis], reference);
                }
                reference[axis] = Some(uv[axis]);
            }
        }
    }
    for (coedge, flags) in traced.iter_mut().zip(&singular) {
        for axis in 0..2 {
            let regular: Vec<usize> = (0..coedge.uv.len())
                .filter(|at| !flags[*at][axis])
                .collect();
            if regular.is_empty() {
                continue;
            }
            let mut nearest = 0_usize;
            for (at, flag) in flags.iter().enumerate().take(coedge.uv.len()) {
                if flag[axis] {
                    while let Some(next) = nearest.checked_add(1).filter(|&next| {
                        next < regular.len()
                            && regular[next].abs_diff(at) < regular[nearest].abs_diff(at)
                    }) {
                        nearest = next;
                    }
                    coedge.uv[at][axis] = coedge.uv[regular[nearest]][axis];
                }
            }
        }
    }
    span_degenerate(carrier, traced)
}

fn span_degenerate(carrier: &Carrier<'_, '_>, traced: &mut [Traced<'_>]) -> Result<(), Refusal> {
    let count = traced.len();
    for at in 0..count {
        if !traced[at].degenerate {
            continue;
        }
        let prev = if at > 0 {
            at.checked_sub(1)
        } else {
            count.checked_sub(1)
        }
        .ok_or_else(|| Refusal::new("empty traced boundary"))?;
        let next = if let Some(n) = at.checked_add(1) {
            if n < count {
                n
            } else {
                0
            }
        } else {
            0
        };
        let before = traced[prev].uv.last().copied();
        let after = traced[next].uv.first().copied();
        let coedge = &mut traced[at];
        if let (Some(before), Some(after)) = (before, after) {
            let place = coedge.uv.first().copied().unwrap_or(before);
            let along_v = carrier.singular(place, 1)? && !carrier.singular(place, 0)?;
            let across = usize::from(!along_v);
            coedge.uv = [before, after]
                .map(|mut end| {
                    end[across] = carrier.nearest_branch(across, place[across], end[across]);
                    end
                })
                .to_vec();
            let point = coedge.points.first().copied();
            if let Some(point) = point {
                coedge.points = vec![point, point];
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
