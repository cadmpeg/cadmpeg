// SPDX-License-Identifier: Apache-2.0
//! The NURBS form of B-rep records: one exact rational NURBS surface for
//! each face, one NURBS curve for each edge, and one parameter-space NURBS
//! curve for each oriented edge when each pcurve has an image (spec §17.3).
//!
//! A face's surface covers the parameter box of the face. Angular parameters
//! map to arc parameters whose knots are angles, so an arc parameter equals
//! its angle at every knot; length parameters map unchanged.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::RefCell;
use std::collections::HashMap;
use std::convert::Infallible;

use super::{
    AnalyticCurve, AnalyticPcurve, AnalyticSurface, Brep, Catalog, CurveKind, EdgeRecord, Form,
    NurbsCurveRecord, NurbsSurfaceRecord, PcurveKind, Reference, SurfaceKind,
};
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::foot::{surface_foot, Foot, FootAxis, FootJet, FootSearch};
use cadmpeg_ir::eval::nurbs_surface_isocurve;
use cadmpeg_ir::geometry::nurbs::arc::{parabola_poles, RationalArc};
use cadmpeg_ir::geometry::nurbs::sides::{side_gap, NaturalBoundary, SIDE_CORNERS};
use cadmpeg_ir::geometry::nurbs::SurfaceParameterAxis;
use cadmpeg_ir::geometry::pcurve::trace::{spline, trace, TraceLimits, TraceNode, TraceSpan};
use cadmpeg_ir::geometry::periods::LoopWalk;
use cadmpeg_ir::math::array::cross;
use cadmpeg_ir::math::period::nearest_turn;
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::numeric::planar::polygon_area_twice;
use cadmpeg_ir::scalar::reflected_knots;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

mod sphere_cap;
mod torus_band;

// resource-cap: MAX_ARC_SPANS = N
pub(crate) const MAX_ARC_SPANS: u32 = 1 << 16;
const BOX_MARGIN: f64 = 1e-6;
const FULL_TURN: f64 = 1e-5;
/// Turns by which a loop may leave the one-turn domain of its face, for the
/// rounding of a whole-turn shift.
const ONE_TURN_FIT: f64 = 1e-12;
const ON_EDGE_SAMPLES: usize = 16;
const ON_EDGE_OFFSET: f64 = 0.43;
const PROJECTION_STEPS: usize = 24;
const SURFACE_STEP: f64 = 1e-7;
const PROJECTION_TRIALS: usize = 16;
const PROJECTION_NEAR: f64 = 1e-8;
/// Largest distance from a line of the points of a straight pcurve, relative
/// to their parameters.
const STRAIGHT: f64 = 1e-13;
/// Largest rounding of a computed point, relative to its coordinates.
const POINT_ROUNDING: f64 = 8.0 * f64::EPSILON;

type V3 = [f64; 3];

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scaled(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn finite<const N: usize>(point: [f64; N]) -> bool {
    point.iter().all(|value| value.is_finite())
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ParamMap {
    Identity,
    Arc(RationalArc),
}

impl ParamMap {
    pub(crate) fn apply(&self, t: f64) -> f64 {
        match self {
            Self::Identity => t,
            Self::Arc(arc) => arc.parameter(t),
        }
    }
}

fn bounded(arc: Option<RationalArc>, [start, end]: [f64; 2]) -> Result<RationalArc, String> {
    arc.filter(|arc| arc.spans() <= MAX_ARC_SPANS)
        .ok_or_else(|| format!("the range [{start}, {end}] states no arc"))
}

fn turn(start: f64, end: f64) -> Result<RationalArc, String> {
    let range = [start, end];
    bounded(RationalArc::circular(range, range), range)
}

fn turn_form(start: f64, end: f64) -> Form {
    if is_full_turn([start, end]) {
        Form::Closed
    } else {
        Form::Open
    }
}

fn arc_record<const N: usize>(
    arc: RationalArc,
    center: [f64; N],
    ex: [f64; N],
    ey: [f64; N],
    form: Form,
) -> (NurbsCurveRecord<N>, ParamMap) {
    let (points, weights) = arc
        .poles()
        .map(|pole| (pole.on(center, ex, ey), pole.weight.get()))
        .unzip();
    (
        NurbsCurveRecord {
            order: 3,
            points,
            weights,
            knots: arc.knots(),
            form,
        },
        ParamMap::Arc(arc),
    )
}

fn elliptic_arc<const N: usize>(
    center: [f64; N],
    ex: [f64; N],
    ey: [f64; N],
    start: f64,
    end: f64,
) -> Result<(NurbsCurveRecord<N>, ParamMap), String> {
    let arc = turn(start, end)?;
    Ok(arc_record(arc, center, ex, ey, turn_form(start, end)))
}

fn hyperbolic_arc(
    center: V3,
    ex: V3,
    ey: V3,
    start: f64,
    end: f64,
) -> Result<(NurbsCurveRecord<3>, ParamMap), String> {
    let range = [start, end];
    let arc = bounded(RationalArc::hyperbolic(range, range), range)?;
    Ok(arc_record(arc, center, ex, ey, Form::Open))
}

fn line<const N: usize>(a: [f64; N], b: [f64; N], start: f64, end: f64) -> NurbsCurveRecord<N> {
    NurbsCurveRecord {
        order: 2,
        points: vec![a, b],
        weights: vec![1.0, 1.0],
        knots: vec![start, start, end, end],
        form: Form::Open,
    }
}

fn axes(frame: &super::Frame) -> (V3, V3, V3, V3) {
    let z = frame.axis;
    let x = frame.ref_direction;
    (frame.position, x, cross(z, x), z)
}

fn analytic_curve(
    curve: &AnalyticCurve,
    start: f64,
    end: f64,
) -> Result<(NurbsCurveRecord<3>, ParamMap), String> {
    let (origin, x_axis, y_axis, z_axis) = axes(&curve.frame);
    let param = |index: usize| {
        curve
            .params
            .get(index)
            .copied()
            .ok_or_else(|| format!("a {} curve has no parameter {index}", curve.kind.token()))
    };
    Ok(match curve.kind {
        CurveKind::Line => (
            line(
                add(origin, scaled(z_axis, start)),
                add(origin, scaled(z_axis, end)),
                start,
                end,
            ),
            ParamMap::Identity,
        ),
        CurveKind::Circle => {
            let radius = param(0)?;
            elliptic_arc(
                origin,
                scaled(x_axis, radius),
                scaled(y_axis, radius),
                start,
                end,
            )?
        }
        CurveKind::Ellipse => elliptic_arc(
            origin,
            scaled(x_axis, param(0)?),
            scaled(y_axis, param(1)?),
            start,
            end,
        )?,
        CurveKind::Parabola => {
            let focal = param(0)?;
            let poles = parabola_poles(
                origin,
                scaled(x_axis, focal),
                scaled(y_axis, focal),
                [start, end],
            );
            (
                NurbsCurveRecord {
                    order: 3,
                    points: poles.to_vec(),
                    weights: vec![1.0, 1.0, 1.0],
                    knots: vec![start, start, start, end, end, end],
                    form: Form::Open,
                },
                ParamMap::Identity,
            )
        }
        CurveKind::Hyperbola => hyperbolic_arc(
            origin,
            scaled(x_axis, param(0)?),
            scaled(y_axis, param(1)?),
            start,
            end,
        )?,
    })
}

fn curve_nurbs(
    brep: &Brep,
    reference: Reference,
    start: f64,
    end: f64,
) -> Result<(NurbsCurveRecord<3>, ParamMap), String> {
    match reference {
        (Catalog::Analytic, index) => {
            let curve = brep
                .analytic_curves
                .get(index)
                .ok_or_else(|| format!("no analytic curve {index}"))?;
            analytic_curve(curve, start, end)
        }
        (Catalog::Nurbs, index) => brep
            .nurbs_curves
            .get(index)
            .cloned()
            .map(|curve| (curve, ParamMap::Identity))
            .ok_or_else(|| format!("no NURBS curve {index}")),
    }
}

pub(crate) fn reversed<const N: usize>(curve: &NurbsCurveRecord<N>) -> NurbsCurveRecord<N> {
    NurbsCurveRecord {
        order: curve.order,
        points: curve.points.iter().rev().copied().collect(),
        weights: curve.weights.iter().rev().copied().collect(),
        knots: reflected_knots(&curve.knots, knot_ends(&curve.knots)),
        form: curve.form,
    }
}

fn knot_ends(knots: &[f64]) -> [f64; 2] {
    [knots.first(), knots.last()].map(|knot| knot.copied().unwrap_or(0.0))
}

type ParamBox = [[f64; 2]; 2];

fn widen(range: &mut [f64; 2], value: f64) {
    range[0] = range[0].min(value);
    range[1] = range[1].max(value);
}

const EMPTY: [f64; 2] = [f64::INFINITY, f64::NEG_INFINITY];

fn whole_turns(travel: f64, turns: f64) -> bool {
    (travel - turns * std::f64::consts::TAU).abs() <= FULL_TURN * std::f64::consts::TAU
}

fn pcurve_points(brep: &Brep, face: usize) -> Option<Vec<[f64; 2]>> {
    let mut out = Vec::new();
    for loop_ in brep
        .faces
        .get(face)?
        .loops
        .iter()
        .filter_map(|index| brep.loops.get(*index))
    {
        for oriented in loop_
            .oriented_edges
            .iter()
            .filter_map(|index| brep.oriented_edges.get(*index))
        {
            match oriented.pcurve? {
                (Catalog::Nurbs, index) => out.extend(brep.nurbs_pcurves.get(index)?.points.iter()),
                (Catalog::Analytic, index) => {
                    let record = brep.analytic_pcurves.get(index)?;
                    let (curve, _) = analytic_pcurve(record).ok()?;
                    out.extend(curve.points);
                }
            }
        }
    }
    Some(out)
}

type Turns = Vec<(usize, [f64; 2])>;

struct LoopTrace {
    uses: Vec<usize>,
    ends: [[f64; 2]; 2],
    u_span: [f64; 2],
    v_span: [f64; 2],
    pole: bool,
}

struct Exact {
    points: Vec<[f64; 2]>,
    turns: Turns,
    loops: Vec<LoopTrace>,
}

fn exact_points(
    brep: &Brep,
    face: usize,
    surface: &AnalyticSurface,
    converted: &Brep,
    tolerance: f64,
) -> Option<Exact> {
    if !matches!(
        surface.kind,
        SurfaceKind::Cylinder | SurfaceKind::Cone | SurfaceKind::Sphere | SurfaceKind::Torus
    ) {
        return None;
    }
    let mut out = Vec::new();
    let mut turns = Vec::new();
    let mut loops = Vec::new();
    for loop_ in brep
        .faces
        .get(face)?
        .loops
        .iter()
        .filter_map(|index| brep.loops.get(*index))
    {
        let mut walk = LoopWalk::new(std::array::from_fn(|axis| {
            (axis < periodic_axes(surface)).then_some(std::f64::consts::TAU)
        }));
        let mut end: Option<[f64; 2]> = None;
        let mut begin: Option<[f64; 2]> = None;
        let mut u_span = EMPTY;
        let mut v_span = EMPTY;
        let mut pole = loop_.vertex.is_some() || !loop_.poles.is_empty();
        for index in &loop_.oriented_edges {
            let oriented = brep.oriented_edges.get(*index)?;
            let guide = match oriented.pcurve? {
                (Catalog::Nurbs, index) => brep.nurbs_pcurves.get(index)?.clone(),
                (Catalog::Analytic, index) => {
                    analytic_pcurve(brep.analytic_pcurves.get(index)?).ok()?.0
                }
            };
            let curve = converted.nurbs_curves.get(oriented.edge)?;
            let range = converted.edges.get(oriented.edge)?.range;
            let analytic = match brep.edges.get(oriented.edge)?.curve {
                Some((Catalog::Analytic, index)) => brep.analytic_curves.get(index),
                _ => None,
            };
            let mut samples = projection_bounds(
                surface,
                &guide,
                curve,
                range,
                oriented.orientation,
                tolerance,
                analytic,
            )?;
            let ends = [*samples.first()?, *samples.last()?];
            let first = if oriented.orientation {
                range[0]
            } else {
                range[1]
            };
            if on_axis(surface, evaluate(curve, first)?) {
                pole = true;
                walk.break_off();
            }
            let shift = walk_periodic_step(&mut walk, ends, false, &mut samples);
            if shift != [0.0; 2] {
                turns.push((*index, shift));
            }
            end = samples.last().copied();
            begin = begin.or(samples.first().copied());
            for point in &samples {
                widen(&mut u_span, point[0]);
                widen(&mut v_span, point[1]);
            }
            out.extend(samples);
        }
        if let Some(vertex) = loop_.vertex.and_then(|vertex| brep.vertices.get(vertex)) {
            out.push(inverse(surface, *vertex, [0.0, 0.0])?);
        }
        if let (Some(begin), Some(end)) = (begin, end) {
            loops.push(LoopTrace {
                uses: loop_.oriented_edges.clone(),
                ends: [begin, end],
                u_span,
                v_span,
                pole,
            });
        } else {
            loops.push(LoopTrace {
                uses: Vec::new(),
                ends: [[0.0; 2]; 2],
                u_span,
                v_span,
                pole: true,
            });
        }
    }
    Some(Exact {
        points: out,
        turns,
        loops,
    })
}

#[derive(Debug, PartialEq)]
struct OneTurn {
    domain: [f64; 2],
    shifts: Vec<(usize, f64)>,
}

fn loop_span(loop_: &LoopTrace, axis: usize) -> [f64; 2] {
    if axis == 0 {
        loop_.u_span
    } else {
        loop_.v_span
    }
}

fn is_full_turn(span: [f64; 2]) -> bool {
    let tau = std::f64::consts::TAU;
    (span[1] - span[0] - tau).abs() <= FULL_TURN * tau
}

fn full_turn_domain(range: [f64; 2]) -> [f64; 2] {
    let tau = std::f64::consts::TAU;
    let low = if range[1] - range[0] <= tau {
        range[0]
    } else {
        f64::midpoint(range[0], range[1]) - std::f64::consts::PI
    };
    [low, low + tau]
}

fn fit_loops_to_domain(
    loops: &[LoopTrace],
    axis: usize,
    domain: [f64; 2],
    seed: Option<usize>,
) -> Option<OneTurn> {
    let tau = std::f64::consts::TAU;
    let fit = ONE_TURN_FIT * tau;
    let pole_fit = FULL_TURN * tau;
    let fits = |span: [f64; 2], shift: f64, margin: f64| {
        span[0] + shift >= domain[0] - margin && span[1] + shift <= domain[1] + margin
    };
    let mut shifts: Vec<(usize, f64)> = Vec::new();
    for (index, loop_) in loops.iter().enumerate() {
        if loop_.uses.is_empty() || seed == Some(index) {
            continue;
        }
        let span = loop_span(loop_, axis);
        let shift = if loop_.pole {
            if !fits(span, 0.0, pole_fit) {
                return None;
            }
            0.0
        } else {
            let turns = ((span[0] - domain[0]) / tau).floor();
            [-turns * tau, -(turns + 1.0) * tau]
                .into_iter()
                .find(|shift| fits(span, *shift, fit))?
        };
        if shift != 0.0 {
            for use_ in &loop_.uses {
                if !shifts.iter().any(|(at, _)| at == use_) {
                    shifts.push((*use_, shift));
                }
            }
        }
    }
    Some(OneTurn { domain, shifts })
}

fn one_turn(surface: &AnalyticSurface, loops: &[LoopTrace]) -> Option<OneTurn> {
    one_turn_axis(surface, loops, 0)
}

fn one_turn_axis(surface: &AnalyticSurface, loops: &[LoopTrace], axis: usize) -> Option<OneTurn> {
    let tau = std::f64::consts::TAU;
    let supported = if axis == 0 {
        matches!(
            surface.kind,
            SurfaceKind::Cylinder | SurfaceKind::Cone | SurfaceKind::Torus
        )
    } else {
        surface.kind == SurfaceKind::Torus
    };
    if !supported || loops.iter().any(|loop_| loop_.pole) {
        return None;
    }
    let finite = |loop_: &LoopTrace| {
        loop_span(loop_, axis)
            .iter()
            .chain(loop_.ends.iter().flatten())
            .all(|value| value.is_finite())
    };
    if !loops.iter().all(finite) {
        return None;
    }
    let reach = BOX_MARGIN * tau;
    let other = usize::from(axis == 0);
    let seamless = |loop_: &LoopTrace| {
        let [start, end] = loop_.ends;
        ((end[axis] - start[axis]).abs() - tau).abs() <= reach
            && (end[other] - start[other]).abs() <= BOX_MARGIN * start[other].abs().max(1.0)
    };
    let first = loops.iter().find(|loop_| seamless(loop_))?;
    let low = first.ends[0][axis].min(first.ends[1][axis]);
    fit_loops_to_domain(loops, axis, [low, low + tau], None)
}

fn closed_turn_axis(
    surface: &AnalyticSurface,
    loops: &[LoopTrace],
    axis: usize,
) -> Option<OneTurn> {
    let supported = if axis == 0 {
        matches!(
            surface.kind,
            SurfaceKind::Cylinder | SurfaceKind::Cone | SurfaceKind::Sphere | SurfaceKind::Torus
        )
    } else {
        surface.kind == SurfaceKind::Torus
    };
    if !supported {
        return None;
    }
    let finite = |loop_: &LoopTrace| {
        loop_.uses.is_empty() || loop_span(loop_, axis).iter().all(|value| value.is_finite())
    };
    if !loops.iter().all(finite) {
        return None;
    }
    let first_index = loops
        .iter()
        .position(|loop_| !loop_.uses.is_empty() && is_full_turn(loop_span(loop_, axis)))?;
    let domain = full_turn_domain(loop_span(&loops[first_index], axis));
    fit_loops_to_domain(loops, axis, domain, Some(first_index))
}

fn add_turns(turns: &mut Turns, shifts: &[(usize, f64)]) {
    add_axis_turns(turns, 0, shifts);
}

fn add_axis_turns(turns: &mut Turns, axis: usize, shifts: &[(usize, f64)]) {
    for (oriented, shift) in shifts {
        match turns.iter_mut().find(|(at, _)| at == oriented) {
            Some((_, turn)) => turn[axis] += shift,
            None => {
                let mut entry = [0.0; 2];
                entry[axis] = *shift;
                turns.push((*oriented, entry));
            }
        }
    }
}

fn periodic_axes(surface: &AnalyticSurface) -> usize {
    if surface.kind == SurfaceKind::Torus {
        2
    } else {
        1
    }
}

pub(crate) fn shift_points(points: &mut [[f64; 2]], shift: [f64; 2]) {
    if shift != [0.0; 2] {
        for point in points {
            *point = [point[0] + shift[0], point[1] + shift[1]];
        }
    }
}

pub(crate) fn walk_periodic_step(
    walk: &mut LoopWalk,
    ends: [[f64; 2]; 2],
    break_after: bool,
    points: &mut [[f64; 2]],
) -> [f64; 2] {
    let shift = walk.step(ends).shift;
    shift_points(points, shift);
    if break_after {
        walk.break_off();
    }
    shift
}

fn shifted(points: &[[f64; 2]], shift: [f64; 2]) -> Vec<[f64; 2]> {
    let mut out = points.to_vec();
    shift_points(&mut out, shift);
    out
}

fn edge_points(brep: &Brep, face: usize, edges: &[NurbsCurveRecord<3>]) -> Vec<V3> {
    let mut out = Vec::new();
    let Some(face) = brep.faces.get(face) else {
        return out;
    };
    for loop_ in face.loops.iter().filter_map(|index| brep.loops.get(*index)) {
        for oriented in loop_
            .oriented_edges
            .iter()
            .filter_map(|index| brep.oriented_edges.get(*index))
        {
            if let Some(curve) = edges.get(oriented.edge) {
                out.extend(curve.points.iter());
            }
        }
        if let Some(vertex) = loop_.vertex.and_then(|vertex| brep.vertices.get(vertex)) {
            out.push(*vertex);
        }
    }
    out
}

fn bounds_of(values: impl Iterator<Item = f64>) -> Option<[f64; 2]> {
    let mut range = EMPTY;
    for value in values {
        widen(&mut range, value);
    }
    (range[0].is_finite() && range[1].is_finite()).then_some(range)
}

fn widened(range: [f64; 2]) -> [f64; 2] {
    let slack = BOX_MARGIN * (range[1] - range[0]).abs().max(range[0].abs()).max(1.0);
    [range[0] - slack, range[1] + slack]
}

fn span(values: impl Iterator<Item = f64>) -> Option<[f64; 2]> {
    bounds_of(values).map(widened)
}

fn periodic_span(values: impl Iterator<Item = f64>) -> Option<[f64; 2]> {
    let range = bounds_of(values)?;
    if is_full_turn(range) {
        Some(full_turn_domain(range))
    } else {
        Some(widened(range))
    }
}

fn analytic_pcurve(record: &AnalyticPcurve) -> Result<(NurbsCurveRecord<2>, ParamMap), String> {
    let x = record.ref_direction;
    let y = [-x[1], x[0]];
    let (a, b) = match record.kind {
        PcurveKind::Circle => {
            let r = *record
                .params
                .first()
                .ok_or("a circle pcurve has no radius")?;
            (r, r)
        }
        PcurveKind::Ellipse => (
            *record
                .params
                .first()
                .ok_or("an ellipse pcurve has no axes")?,
            *record
                .params
                .get(1)
                .ok_or("an ellipse pcurve has no minor axis")?,
        ),
    };
    let [t0, t1] = record.range;
    let ex = [x[0] * a, x[1] * a];
    let ey = [y[0] * b, y[1] * b];
    if t1 >= t0 {
        elliptic_arc(record.position, ex, ey, t0, t1)
    } else {
        let (curve, map) = elliptic_arc(record.position, ex, ey, t1, t0)?;
        Ok((reversed(&curve), map))
    }
}

struct Surface {
    record: NurbsSurfaceRecord,
    maps: [ParamMap; 2],
}

fn revolved(
    profile: &NurbsCurveRecord<3>,
    origin: V3,
    axis: V3,
    start: f64,
    end: f64,
) -> Result<(NurbsSurfaceRecord, ParamMap), String> {
    let arc = turn(start, end)?;
    let frames: Vec<[V3; 3]> = profile
        .points
        .iter()
        .map(|point| {
            let offset = sub(*point, origin);
            let along = scaled(axis, dot(offset, axis));
            let radial = sub(offset, along);
            [add(origin, along), radial, cross(axis, radial)]
        })
        .collect();
    let (points, weights) = arc
        .poles()
        .flat_map(|pole| {
            frames
                .iter()
                .zip(&profile.weights)
                .map(move |(&[center, x, y], weight)| {
                    (pole.on(center, x, y), pole.weight.get() * weight)
                })
        })
        .unzip();
    let u_knots = arc.knots();
    Ok((
        NurbsSurfaceRecord {
            u_order: 3,
            v_order: profile.order,
            u_count: u_knots
                .len()
                .checked_sub(3)
                .ok_or_else(|| "revolved surface has too few u knots".to_owned())?,
            v_count: profile.points.len(),
            u_form: turn_form(start, end),
            v_form: profile.form,
            points,
            weights,
            u_knots,
            v_knots: profile.knots.clone(),
        },
        ParamMap::Arc(arc),
    ))
}

fn extruded(
    profile: &NurbsCurveRecord<3>,
    direction: V3,
    start: f64,
    end: f64,
) -> NurbsSurfaceRecord {
    let mut points = Vec::new();
    let mut weights = Vec::new();
    for (point, weight) in profile.points.iter().zip(&profile.weights) {
        points.push(add(*point, scaled(direction, start)));
        points.push(add(*point, scaled(direction, end)));
        weights.push(*weight);
        weights.push(*weight);
    }
    NurbsSurfaceRecord {
        u_order: profile.order,
        v_order: 2,
        u_count: profile.points.len(),
        v_count: 2,
        u_form: profile.form,
        v_form: Form::Open,
        points,
        weights,
        u_knots: profile.knots.clone(),
        v_knots: vec![start, start, end, end],
    }
}

fn face_box(
    brep: &Brep,
    face: usize,
    surface: &AnalyticSurface,
    converted: &Brep,
    tolerance: f64,
) -> Result<(ParamBox, Turns), String> {
    let (origin, x_axis, y_axis, z_axis) = axes(&surface.frame);
    let points = edge_points(brep, face, &converted.nurbs_curves);
    let projected = |direction: V3| {
        span(
            points
                .iter()
                .map(|point| dot(sub(*point, origin), direction)),
        )
    };
    let (pcurves, mut turns, exact_loops, whole, cap) =
        match exact_points(brep, face, surface, converted, tolerance) {
            Some(exact) => {
                let record = brep.faces.get(face);
                let listed = record.is_some_and(|record| record.loops.len() == exact.loops.len());
                let whole = listed
                    .then(|| {
                        one_turn(surface, &exact.loops)
                            .or_else(|| closed_turn_axis(surface, &exact.loops, 0))
                    })
                    .flatten();
                let cap = match record.filter(|_| listed) {
                    Some(record) => {
                        sphere_cap::pole_cap(face, surface, record.same_sense, &exact.loops)?
                    }
                    None => None,
                };
                (
                    Some(exact.points),
                    exact.turns,
                    listed.then_some(exact.loops),
                    whole,
                    cap,
                )
            }
            None => (pcurve_points(brep, face), Vec::new(), None, None, None),
        };
    let u_domain = whole.as_ref().map(|whole| whole.domain);
    add_turns(
        &mut turns,
        &whole.map(|whole| whole.shifts).unwrap_or_default(),
    );
    let has_full_turn = |axis: usize| {
        exact_loops.as_ref().is_some_and(|loops| {
            loops
                .iter()
                .any(|loop_| !loop_.uses.is_empty() && is_full_turn(loop_span(loop_, axis)))
        })
    };
    let from_pcurves = |axis: usize| {
        pcurves
            .as_ref()
            .and_then(|points| span(points.iter().map(|point| point[axis])))
    };
    let from_periodic = |axis: usize| {
        pcurves.as_ref().and_then(|points| {
            let values = points.iter().map(|point| point[axis]);
            if has_full_turn(axis) {
                span(values)
            } else {
                periodic_span(values)
            }
        })
    };
    let full = [0.0, std::f64::consts::TAU];
    let latitude = [-std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2];
    let missing = || format!("face {face} has no parameter range");
    let (band, mut turns) =
        torus_band::tube_band(brep, face, surface, turns, exact_loops.as_deref())?;
    let v_torus = if band.is_none() {
        exact_loops
            .as_deref()
            .and_then(|loops| {
                one_turn_axis(surface, loops, 1).or_else(|| closed_turn_axis(surface, loops, 1))
            })
            .map(|whole| {
                add_axis_turns(&mut turns, 1, &whole.shifts);
                whole.domain
            })
    } else {
        None
    };
    let parameter_box = match surface.kind {
        SurfaceKind::Plane => [
            projected(x_axis).ok_or_else(missing)?,
            projected(y_axis).ok_or_else(missing)?,
        ],
        SurfaceKind::Cylinder | SurfaceKind::Cone => [
            u_domain.or_else(|| from_periodic(0)).unwrap_or(full),
            from_pcurves(1)
                .or_else(|| projected(z_axis))
                .ok_or_else(missing)?,
        ],
        SurfaceKind::Sphere => {
            let mut v_range = cap.or_else(|| from_pcurves(1)).unwrap_or(latitude);
            v_range = [v_range[0].max(latitude[0]), v_range[1].min(latitude[1])];
            [
                u_domain.or_else(|| from_periodic(0)).unwrap_or(full),
                v_range,
            ]
        }
        SurfaceKind::Torus => [
            u_domain.or_else(|| from_periodic(0)).unwrap_or(full),
            band.or(v_torus)
                .or_else(|| from_periodic(1))
                .unwrap_or(full),
        ],
        SurfaceKind::Extrusion => {
            let profile = surface.profile.ok_or("an extrusion has no profile curve")?;
            let profile_points: Vec<V3> = match profile {
                (Catalog::Nurbs, index) => brep
                    .nurbs_curves
                    .get(index)
                    .map(|curve| curve.points.clone())
                    .unwrap_or_default(),
                (Catalog::Analytic, _) => Vec::new(),
            };
            let along = |direction: V3| {
                profile_points
                    .iter()
                    .map(move |point| dot(*point, direction))
            };
            let v_range = from_pcurves(1).or_else(|| {
                let edge = span(points.iter().map(|point| dot(*point, z_axis)))?;
                let base = span(along(z_axis))?;
                Some([edge[0] - base[1], edge[1] - base[0]])
            });
            [
                from_pcurves(0)
                    .or_else(|| profile_domain(brep, profile))
                    .ok_or_else(missing)?,
                v_range.ok_or_else(missing)?,
            ]
        }
        SurfaceKind::Revolution => {
            let profile = surface
                .profile
                .ok_or("a surface of revolution has no profile curve")?;
            [
                from_periodic(0).unwrap_or(full),
                from_pcurves(1)
                    .or_else(|| profile_domain(brep, profile))
                    .ok_or_else(missing)?,
            ]
        }
    };
    Ok((parameter_box, turns))
}

fn profile_domain(brep: &Brep, profile: Reference) -> Option<[f64; 2]> {
    let (Catalog::Nurbs, index) = profile else {
        return None;
    };
    let curve = brep.nurbs_curves.get(index)?;
    Some([
        *curve
            .order
            .checked_sub(1)
            .and_then(|at| curve.knots.get(at))?,
        *curve.knots.get(curve.points.len())?,
    ])
}

fn analytic_surface(
    brep: &Brep,
    face: usize,
    surface: &AnalyticSurface,
    converted: &Brep,
    tolerance: f64,
) -> Result<(Surface, Turns), String> {
    let (origin, x_axis, y_axis, z_axis) = axes(&surface.frame);
    let ([u_range, v_range], turns) = face_box(brep, face, surface, converted, tolerance)?;
    let param = |index: usize| {
        surface.params.get(index).copied().ok_or_else(|| {
            format!(
                "a {} surface has no parameter {index}",
                surface.kind.token()
            )
        })
    };
    let profile_curve = |range: [f64; 2]| -> Result<(NurbsCurveRecord<3>, ParamMap), String> {
        let profile = surface
            .profile
            .ok_or_else(|| format!("a {} surface has no profile curve", surface.kind.token()))?;
        curve_nurbs(brep, profile, range[0], range[1])
    };
    let nurbs = match surface.kind {
        SurfaceKind::Plane => {
            let corner = |a: f64, b: f64| add(origin, add(scaled(x_axis, a), scaled(y_axis, b)));
            Surface {
                record: NurbsSurfaceRecord {
                    u_order: 2,
                    v_order: 2,
                    u_count: 2,
                    v_count: 2,
                    u_form: Form::Open,
                    v_form: Form::Open,
                    points: vec![
                        corner(u_range[0], v_range[0]),
                        corner(u_range[0], v_range[1]),
                        corner(u_range[1], v_range[0]),
                        corner(u_range[1], v_range[1]),
                    ],
                    weights: vec![1.0; 4],
                    u_knots: vec![u_range[0], u_range[0], u_range[1], u_range[1]],
                    v_knots: vec![v_range[0], v_range[0], v_range[1], v_range[1]],
                },
                maps: [ParamMap::Identity, ParamMap::Identity],
            }
        }
        SurfaceKind::Cylinder | SurfaceKind::Cone => {
            let radius = param(0)?;
            let slope = if surface.kind == SurfaceKind::Cone {
                param(1)?.portable_tan()
            } else {
                0.0
            };
            let at = |height: f64| {
                add(
                    origin,
                    add(
                        scaled(x_axis, radius + height * slope),
                        scaled(z_axis, height),
                    ),
                )
            };
            let profile = line(at(v_range[0]), at(v_range[1]), v_range[0], v_range[1]);
            let (record, map) = revolved(&profile, origin, z_axis, u_range[0], u_range[1])?;
            Surface {
                record,
                maps: [map, ParamMap::Identity],
            }
        }
        SurfaceKind::Sphere => {
            let radius = param(0)?;
            let (profile, profile_map) = elliptic_arc(
                origin,
                scaled(x_axis, radius),
                scaled(z_axis, radius),
                v_range[0],
                v_range[1],
            )?;
            let (record, map) = revolved(&profile, origin, z_axis, u_range[0], u_range[1])?;
            Surface {
                record,
                maps: [map, profile_map],
            }
        }
        SurfaceKind::Torus => {
            let (major, minor) = (param(0)?, param(1)?);
            let (profile, profile_map) = elliptic_arc(
                add(origin, scaled(x_axis, major)),
                scaled(x_axis, minor),
                scaled(z_axis, minor),
                v_range[0],
                v_range[1],
            )?;
            let (record, map) = revolved(&profile, origin, z_axis, u_range[0], u_range[1])?;
            Surface {
                record,
                maps: [map, profile_map],
            }
        }
        SurfaceKind::Extrusion => {
            let (profile, map) = profile_curve(u_range)?;
            Surface {
                record: extruded(&profile, z_axis, v_range[0], v_range[1]),
                maps: [map, ParamMap::Identity],
            }
        }
        SurfaceKind::Revolution => {
            let (profile, profile_map) = profile_curve(v_range)?;
            let (record, map) = revolved(&profile, origin, z_axis, u_range[0], u_range[1])?;
            Surface {
                record,
                maps: [map, profile_map],
            }
        }
    };
    Ok((nurbs, turns))
}

pub(crate) fn evaluate<const N: usize>(curve: &NurbsCurveRecord<N>, t: f64) -> Option<[f64; N]> {
    super::nurbs::point_at(
        curve.order.checked_sub(1)?,
        &curve.knots,
        &curve.points,
        &curve.weights,
        t,
    )
}

pub(crate) fn segment<const N: usize>(
    curve: &NurbsCurveRecord<N>,
    start: f64,
    end: f64,
) -> Option<NurbsCurveRecord<N>> {
    let part = super::nurbs::Nurbs::from_record(curve)?.segment(start, end)?;
    Some(NurbsCurveRecord {
        order: part.degree.checked_add(1)?,
        points: part.points,
        weights: part.weights,
        knots: part.knots,
        form: Form::Open,
    })
}

// resource-cap: MAX_TRACE_DEPTH = N
const MAX_TRACE_DEPTH: u32 = 12;
const FIRST_SPANS: usize = 4;
const DIFFERENCE_STEP: f64 = 1e-5;
const ALONG_SLACK: f64 = 64.0;

#[derive(Debug, Clone, Copy)]
struct TraceTolerance<'a> {
    parameters: f64,
    on: Option<(&'a NurbsSurfaceRecord, f64)>,
}

impl TraceTolerance<'static> {
    const fn in_parameters(parameters: f64) -> Self {
        Self {
            parameters,
            on: None,
        }
    }
}

impl TraceTolerance<'_> {
    fn share(&self, span: &TraceSpan, fraction: f64, exact: [f64; 2]) -> f64 {
        let fitted = span.point(fraction);
        let along = span.direction(fraction);
        let offset = [exact[0] - fitted.u, exact[1] - fitted.v];
        let flat = deviation([offset[0], offset[1], 0.0], [along.u, along.v, 0.0]);
        let share = flat / self.parameters;
        let Some((surface, model)) = self.on else {
            return share;
        };
        let Some((_, [du, dv])) = surface_jet(surface, exact) else {
            return share;
        };
        let lifted = |u: f64, v: f64| add(scaled(du, u), scaled(dv, v));
        share.max(deviation(lifted(offset[0], offset[1]), lifted(along.u, along.v)) / model)
    }
}

fn deviation(offset: V3, along: V3) -> f64 {
    let length = |vector: V3| cadmpeg_ir::math::Vector3::from(vector).norm();
    let (speed, distance) = (length(along), length(offset));
    let across = if speed > 0.0 {
        length(cross(offset, along)) / speed
    } else {
        distance
    };
    across.max(distance / ALONG_SLACK)
}

struct NoImage;

/// The line between the ends of `nodes`, when `image` is linear at each node
/// and between the nodes, apart from rounding.
fn straight(
    nodes: &[TraceNode],
    image: &dyn Fn(f64) -> Option<[f64; 2]>,
) -> Option<NurbsCurveRecord<2>> {
    let (first, last) = (nodes.first()?, nodes.last()?);
    let (a, b) = ([first.uv.u, first.uv.v], [last.uv.u, last.uv.v]);
    let on_line = |t: f64| {
        let part = (t - first.t) / (last.t - first.t);
        image(t).is_some_and(|point| {
            (0..2).all(|axis| {
                let at = a[axis] + (b[axis] - a[axis]) * part;
                (point[axis] - at).abs() <= STRAIGHT * at.abs().max(1.0)
            })
        })
    };
    let between = |pair: &[TraceNode]| pair[0].t + (pair[1].t - pair[0].t) * ON_EDGE_OFFSET;
    (nodes.iter().all(|node| on_line(node.t))
        && nodes.windows(2).all(|pair| on_line(between(pair))))
    .then(|| line(a, b, first.t, last.t))
}

fn traced(
    image: &dyn Fn(f64) -> Option<[f64; 2]>,
    start: f64,
    end: f64,
    tolerance: TraceTolerance<'_>,
) -> Option<NurbsCurveRecord<2>> {
    let known = RefCell::new(HashMap::new());
    let image_at = |t: f64| -> Result<[f64; 2], NoImage> {
        if let Some(value) = known.borrow().get(&t.to_bits()) {
            return Ok(*value);
        }
        let value = image(t).ok_or(NoImage)?;
        known.borrow_mut().insert(t.to_bits(), value);
        Ok(value)
    };
    let node = |t: f64, width: f64| -> Result<TraceNode, NoImage> {
        let step = width * DIFFERENCE_STEP;
        let (low, high) = ((t - step).max(start), (t + step).min(end));
        let (a, b) = (image_at(low)?, image_at(high)?);
        let [u, v] = image_at(t)?;
        Ok(TraceNode {
            tangent: Some(Point2::new(
                (b[0] - a[0]) / (high - low),
                (b[1] - a[1]) / (high - low),
            )),
            ..TraceNode::new(t, Point2::new(u, v))
        })
    };
    let count = cadmpeg_core::convert::f64_from_index(FIRST_SPANS)?;
    let width = (end - start) / count;
    let nodes = (0..=FIRST_SPANS)
        .map(|index| {
            let t = if index == FIRST_SPANS {
                end
            } else {
                start + (end - start) * cadmpeg_core::convert::f64_from_index(index)? / count
            };
            node(t, width).ok()
        })
        .collect::<Option<Vec<_>>>()?;
    if let Some(straight) = straight(&nodes, &|t| image_at(t).ok()) {
        return Some(straight);
    }
    let traced = trace(
        &nodes,
        TraceLimits {
            gap: 1.0,
            depth: MAX_TRACE_DEPTH,
            nodes: usize::MAX,
        },
        |span, fraction| {
            let exact = image_at(span.parameter(fraction))?;
            Ok::<_, NoImage>(tolerance.share(span, fraction, exact))
        },
        |span| {
            let half = (span.range[1] - span.range[0]) / 2.0;
            Ok(Some((node(span.parameter(0.5), half)?, 0.0)))
        },
    )
    .ok()?;
    let curve = spline(&traced.nodes)?;
    let points: Vec<[f64; 2]> = curve
        .control_points()
        .into_iter()
        .map(|point| [point.u, point.v])
        .collect();
    Some(NurbsCurveRecord {
        order: 4,
        weights: vec![1.0; points.len()],
        points,
        knots: curve.knots().iter().copied().collect(),
        form: Form::Open,
    })
}

fn mapped_point(point: [f64; 2], maps: &[ParamMap; 2]) -> [f64; 2] {
    [maps[0].apply(point[0]), maps[1].apply(point[1])]
}

/// The straight spans of `curve`, each traced with its image under `maps`.
fn mapped_polyline(
    curve: &NurbsCurveRecord<2>,
    maps: &[ParamMap; 2],
    tolerance: TraceTolerance<'_>,
) -> Option<NurbsCurveRecord<2>> {
    let image = |t: f64| evaluate(curve, t).map(|point| mapped_point(point, maps));
    let mut out: Option<NurbsCurveRecord<2>> = None;
    for ends in curve.knots.get(1..=curve.points.len())?.windows(2) {
        let [start, end] = [ends[0], ends[1]];
        if start >= end {
            continue;
        }
        let span = traced(&image, start, end, tolerance)?;
        match &mut out {
            None => out = Some(span),
            Some(out) => {
                out.knots.pop();
                out.knots.extend(span.knots.get(span.order..)?);
                out.points.extend(span.points.get(1..)?);
                out.weights.extend(span.weights.get(1..)?);
            }
        }
    }
    out
}

fn mapped_pcurve(
    curve: &NurbsCurveRecord<2>,
    maps: &[ParamMap; 2],
    tolerance: TraceTolerance<'_>,
) -> Option<NurbsCurveRecord<2>> {
    let keeps_line = |points: &[[f64; 2]]| {
        maps.iter().enumerate().all(|(axis, map)| {
            *map == ParamMap::Identity || points.iter().all(|point| point[axis] == points[0][axis])
        })
    };
    let straight = curve.order == 2;
    let along_axes = || {
        curve
            .points
            .windows(2)
            .all(|ends| keeps_line(ends) || (0..2).any(|axis| ends[0][axis] == ends[1][axis]))
    };
    let out = if keeps_line(&curve.points) || straight && along_axes() {
        let mut out = curve.clone();
        for point in &mut out.points {
            *point = mapped_point(*point, maps);
        }
        out
    } else if straight {
        mapped_polyline(curve, maps, tolerance)?
    } else {
        let domain = [
            *curve
                .order
                .checked_sub(1)
                .and_then(|at| curve.knots.get(at))?,
            *curve.knots.get(curve.points.len())?,
        ];
        traced(
            &|t| evaluate(curve, t).map(|point| mapped_point(point, maps)),
            domain[0],
            domain[1],
            tolerance,
        )?
    };
    out.points.iter().all(|point| finite(*point)).then_some(out)
}

fn on_axis(surface: &AnalyticSurface, point: V3) -> bool {
    let (origin, x_axis, y_axis, _) = axes(&surface.frame);
    let d = sub(point, origin);
    let radial = dot(d, x_axis).portable_hypot(dot(d, y_axis));
    radial <= surface.params.first().copied().unwrap_or(1.0).abs() * f64::EPSILON.sqrt()
}

fn inverse(surface: &AnalyticSurface, point: V3, guide: [f64; 2]) -> Option<[f64; 2]> {
    let (origin, x_axis, y_axis, z_axis) = axes(&surface.frame);
    let d = sub(point, origin);
    let (dx, dy, dz) = (dot(d, x_axis), dot(d, y_axis), dot(d, z_axis));
    let radial = dx.portable_hypot(dy);
    let branch = |angle: f64, near: f64| nearest_turn(angle, near, std::f64::consts::TAU);
    let param = |position: usize| surface.params.get(position).copied();
    let side = match surface.kind {
        SurfaceKind::Cone => 1.0_f64.copysign(param(0)? + dz * param(1)?.portable_tan()),
        SurfaceKind::Cylinder | SurfaceKind::Sphere => 1.0_f64.copysign(param(0)?),
        _ => 1.0,
    };
    let u = if on_axis(surface, point) {
        guide[0]
    } else {
        let angle = branch((side * dy).portable_atan2(side * dx), guide[0]);
        // Near the axis, the rounding of the point is a large angle.
        let size = [point, origin].into_iter().flatten();
        let size = size.fold(0.0_f64, |size, value| size.max(value.abs()));
        if (angle - guide[0]).abs() * radial <= POINT_ROUNDING * size {
            guide[0]
        } else {
            angle
        }
    };
    Some(match surface.kind {
        SurfaceKind::Cylinder | SurfaceKind::Cone => [u, dz],
        SurfaceKind::Sphere => [u, (side * dz).portable_atan2(radial)],
        SurfaceKind::Torus => {
            let (major, minor) = (param(0)?, param(1)?);
            let tube = 1.0_f64.copysign(minor);
            let around = |radial: f64| {
                let (across, along) = (tube * (radial - major), tube * dz);
                branch(along.portable_atan2(across), guide[1])
            };
            let outer = [u, around(radial)];
            if minor.abs() <= major.abs() {
                return Some(outer);
            }
            let across_axis = branch(u + std::f64::consts::PI, guide[0]);
            let inner = [across_axis, around(-radial)];
            let off = |uv: [f64; 2]| (uv[0] - guide[0]).portable_hypot(uv[1] - guide[1]);
            if off(inner) < off(outer) {
                inner
            } else {
                outer
            }
        }
        SurfaceKind::Plane | SurfaceKind::Extrusion | SurfaceKind::Revolution => return None,
    })
}

const BRANCH_SAMPLES: usize = 32;

fn angle_branches(
    surface: &AnalyticSurface,
    point: &dyn Fn(f64) -> Option<V3>,
    guide: &dyn Fn(f64) -> Option<[f64; 2]>,
) -> Option<Vec<[f64; 2]>> {
    let count = cadmpeg_core::convert::f64_from_index(BRANCH_SAMPLES)?;
    let fractions: Vec<f64> = (0..=BRANCH_SAMPLES)
        .map(|index| cadmpeg_core::convert::f64_from_index(index).map(|index| index / count))
        .collect::<Option<_>>()?;
    let guides: Vec<[f64; 2]> = fractions
        .iter()
        .map(|fraction| guide(*fraction))
        .collect::<Option<_>>()?;
    let mut samples: Vec<[f64; 2]> = Vec::with_capacity(fractions.len());
    for (fraction, guided) in fractions.iter().zip(&guides) {
        let near = samples.last().copied().unwrap_or(*guided);
        samples.push(inverse(surface, point(*fraction)?, near)?);
    }
    let periodic = if surface.kind == SurfaceKind::Torus {
        2
    } else {
        1
    };
    for axis in 0..periodic {
        let mut turns: Vec<f64> = samples
            .iter()
            .zip(&guides)
            .map(|(sample, guided)| ((guided[axis] - sample[axis]) / std::f64::consts::TAU).round())
            .collect();
        turns.sort_by(f64::total_cmp);
        let shift = turns
            .chunk_by(|a, b| a == b)
            .max_by_key(|run| run.len())
            .and_then(|run| run.first().copied())?;
        for sample in &mut samples {
            sample[axis] += shift * std::f64::consts::TAU;
        }
    }
    Some(samples)
}

fn along_samples(samples: &[[f64; 2]], fraction: f64) -> Option<[f64; 2]> {
    let last = samples.len().checked_sub(1)?;
    let at = fraction.clamp(0.0, 1.0) * cadmpeg_core::convert::f64_from_index(last)?;
    let low = (0..last)
        .rev()
        .find(|index| {
            cadmpeg_core::convert::f64_from_index(*index).is_some_and(|index| index <= at)
        })
        .unwrap_or(0);
    let weight = at - cadmpeg_core::convert::f64_from_index(low)?;
    let (a, b) = (
        samples.get(low)?,
        low.checked_add(1)
            .and_then(|next| samples.get(next))
            .unwrap_or(&samples[low]),
    );
    Some(std::array::from_fn(|axis| {
        a[axis] + (b[axis] - a[axis]) * weight
    }))
}

fn projection_bounds(
    surface: &AnalyticSurface,
    guide: &NurbsCurveRecord<2>,
    curve: &NurbsCurveRecord<3>,
    range: [f64; 2],
    forward: bool,
    tolerance: f64,
    analytic: Option<&AnalyticCurve>,
) -> Option<Vec<[f64; 2]>> {
    let identity = [ParamMap::Identity, ParamMap::Identity];
    let full = || {
        let tolerance = TraceTolerance::in_parameters(tolerance);
        projected_pcurve(surface, guide, curve, range, forward, &identity, tolerance)
            .map(|c| c.points)
    };
    if !matches!(surface.kind, SurfaceKind::Cylinder | SurfaceKind::Cone) {
        return full();
    }
    let Some(edge) = analytic else {
        return full();
    };
    let axis = surface.frame.axis;
    let offset = sub(edge.frame.position, surface.frame.position);
    match edge.kind {
        CurveKind::Line if dot(cross(axis, offset), edge.frame.axis) == 0.0 => {}
        CurveKind::Circle
            if cross(axis, edge.frame.axis) == [0.0; 3] && cross(axis, offset) == [0.0; 3] => {}
        _ => return full(),
    }
    let low = *guide.knots.get(guide.order.checked_sub(1)?)?;
    let high = *guide.knots.get(guide.points.len())?;
    let point = |fraction: f64| {
        let t = if forward {
            range[0] + (range[1] - range[0]) * fraction
        } else {
            range[1] - (range[1] - range[0]) * fraction
        };
        let p = evaluate(curve, t)?;
        (!on_axis(surface, p)).then_some(p)
    };
    let Some(samples) = angle_branches(surface, &point, &|fraction| {
        evaluate(guide, low + (high - low) * fraction)
    }) else {
        return full();
    };
    if (0..2).any(|axis| {
        let other = usize::from(axis == 0);
        samples.iter().all(|p| p[axis] == samples[0][axis])
            && (samples.windows(2).all(|w| w[0][other] <= w[1][other])
                || samples.windows(2).all(|w| w[0][other] >= w[1][other]))
    }) {
        Some(samples)
    } else {
        full()
    }
}

fn projected_pcurve(
    surface: &AnalyticSurface,
    guide: &NurbsCurveRecord<2>,
    curve: &NurbsCurveRecord<3>,
    range: [f64; 2],
    forward: bool,
    maps: &[ParamMap; 2],
    tolerance: TraceTolerance<'_>,
) -> Option<NurbsCurveRecord<2>> {
    let guide_domain = [
        *guide
            .order
            .checked_sub(1)
            .and_then(|at| guide.knots.get(at))?,
        *guide.knots.get(guide.points.len())?,
    ];
    let point = |fraction: f64| {
        let t = if forward {
            range[0] + (range[1] - range[0]) * fraction
        } else {
            range[1] - (range[1] - range[0]) * fraction
        };
        evaluate(curve, t)
    };
    let guided = |fraction: f64| {
        evaluate(
            guide,
            guide_domain[0] + (guide_domain[1] - guide_domain[0]) * fraction,
        )
    };
    let branches = angle_branches(surface, &point, &guided)?;
    let image = |fraction: f64| {
        let point = point(fraction)?;
        let near = if on_axis(surface, point) {
            guided(fraction)?
        } else {
            along_samples(&branches, fraction)?
        };
        inverse(surface, point, near).map(|uv| mapped_point(uv, maps))
    };
    traced(&image, 0.0, 1.0, tolerance)
}

const STACK_ORDER: usize = 16;

struct BasisBuffer {
    stack: [f64; 4 * STACK_ORDER],
    heap: Vec<f64>,
}

impl BasisBuffer {
    const fn new() -> Self {
        Self {
            stack: [0.0; 4 * STACK_ORDER],
            heap: Vec::new(),
        }
    }

    fn zeroed(&mut self, len: usize) -> &mut [f64] {
        if len <= self.stack.len() {
            let values = &mut self.stack[..len];
            values.fill(0.0);
            values
        } else {
            self.heap.clear();
            self.heap.resize(len, 0.0);
            &mut self.heap
        }
    }
}

fn basis<'b, const PARTIALS: bool>(
    knots: &[f64],
    degree: usize,
    count: usize,
    t: f64,
    buffer: &'b mut BasisBuffer,
) -> Option<(usize, &'b [f64], &'b [f64])> {
    let low = *knots.get(degree)?;
    let high = *knots.get(count)?;
    let t = t.clamp(low, high);
    let end = knots
        .get(degree..count)?
        .partition_point(|k| *k <= t && *k < high);
    let span = if end > 0 {
        degree.checked_add(end)?.checked_sub(1)?
    } else {
        degree
    };
    let order = knots.get(..=degree)?.len();
    let buffer = buffer.zeroed(order.checked_mul(4)?);
    let (values, rest) = buffer.split_at_mut(order);
    let (partials, sides) = rest.split_at_mut(order);
    let (left, right) = sides.split_at_mut(order);
    values[0] = 1.0;
    for level in 1..=degree {
        let left_idx = span.checked_add(1)?.checked_sub(level)?;
        let right_idx = span.checked_add(level)?;
        left[level] = t - *knots.get(left_idx)?;
        right[level] = *knots.get(right_idx)? - t;
        let mut saved = 0.0;
        let mut slope = 0.0;
        for index in 0..level {
            let next_idx = index.checked_add(1)?;
            let left_off = level.checked_sub(index)?;
            let denominator = right[next_idx] + left[left_off];
            let term = if denominator == 0.0 {
                0.0
            } else {
                values[index] / denominator
            };
            if PARTIALS {
                let change = if denominator == 0.0 {
                    0.0
                } else {
                    partials[index] / denominator
                };
                partials[index] = slope - term + right[next_idx] * change;
                slope = term + left[left_off] * change;
            }
            values[index] = saved + right[next_idx] * term;
            saved = left[left_off] * term;
        }
        values[level] = saved;
        partials[level] = slope;
    }
    Some((span, values, partials))
}

pub(crate) fn surface_homogeneous(surface: &NurbsSurfaceRecord, uv: [f64; 2]) -> Option<[f64; 4]> {
    Some(surface_sample::<false>(surface, uv)?[0])
}

fn surface_sample<const PARTIALS: bool>(
    surface: &NurbsSurfaceRecord,
    [u, v]: [f64; 2],
) -> Option<[[f64; 4]; 3]> {
    let (p, q) = (
        surface.u_order.checked_sub(1)?,
        surface.v_order.checked_sub(1)?,
    );
    let (mut u_buffer, mut v_buffer) = (BasisBuffer::new(), BasisBuffer::new());
    let (u_span, u_basis, du) =
        basis::<PARTIALS>(&surface.u_knots, p, surface.u_count, u, &mut u_buffer)?;
    let (v_span, v_basis, dv) =
        basis::<PARTIALS>(&surface.v_knots, q, surface.v_count, v, &mut v_buffer)?;
    let mut sums = [[0.0; 4]; 3];
    for (a, nu) in u_basis.iter().enumerate() {
        for (b, nv) in v_basis.iter().enumerate() {
            let index = u_span
                .checked_sub(p)?
                .checked_add(a)?
                .checked_mul(surface.v_count)?
                .checked_add(v_span.checked_sub(q)?.checked_add(b)?)?;
            let weight = surface.weights.get(index)?;
            let point = surface.points.get(index)?;
            let mut accumulate = |lane: usize, scale: f64| {
                let sum = &mut sums[lane];
                for axis in 0..3 {
                    sum[axis] += point[axis] * scale;
                }
                sum[3] += scale;
            };
            accumulate(0, weight * nu * nv);
            if PARTIALS {
                accumulate(1, weight * du[a] * nv);
                accumulate(2, weight * nu * dv[b]);
            }
        }
    }
    Some(sums)
}

pub(crate) fn surface_point(surface: &NurbsSurfaceRecord, uv: [f64; 2]) -> Option<V3> {
    let sum = surface_homogeneous(surface, uv)?;
    (sum[3] != 0.0).then(|| [sum[0] / sum[3], sum[1] / sum[3], sum[2] / sum[3]])
}

pub(crate) fn surface_domain(surface: &NurbsSurfaceRecord) -> Option<ParamBox> {
    Some([
        [
            *surface.u_knots.get(surface.u_order.checked_sub(1)?)?,
            *surface.u_knots.get(surface.u_count)?,
        ],
        [
            *surface.v_knots.get(surface.v_order.checked_sub(1)?)?,
            *surface.v_knots.get(surface.v_count)?,
        ],
    ])
}

fn project(surface: &NurbsSurfaceRecord, point: V3, start: [f64; 2]) -> Option<[f64; 2]> {
    let domain = surface_domain(surface)?;
    let search = FootSearch {
        axes: domain.map(FootAxis::between),
        steps: PROJECTION_STEPS,
        trials: PROJECTION_TRIALS,
        reach: 0.0,
    };
    let start = [FiniteReal::new(start[0])?, FiniteReal::new(start[1])?];
    let foot = |start: [FiniteReal; 2], jet: &dyn Fn([f64; 2]) -> Option<(V3, [V3; 2])>| {
        surface_foot(&search, Point3::from(point), start, |parameters, _| {
            Ok::<_, Infallible>(
                jet(parameters.map(FiniteReal::get)).and_then(|(at, [du, dv])| {
                    Some(FootJet {
                        partials: Some([
                            FiniteVector3::new(du.into())?,
                            FiniteVector3::new(dv.into())?,
                        ]),
                        ..FootJet::new(FinitePoint3::new(at.into())?)
                    })
                }),
            )
        })
        .unwrap_or_else(|never| match never {})
    };
    let near = |foot: &Foot<2>| foot.distance <= PROJECTION_NEAR;
    let exact = foot(start, &|uv| surface_jet(surface, uv));
    if let Some(foot) = exact.filter(near) {
        return Some(foot.parameters.map(FiniteReal::get));
    }
    foot(exact.map_or(start, |foot| foot.parameters), &|uv| {
        differenced_jet(surface, domain, uv)
    })
    .filter(|foot| foot.settled || near(foot))
    .map(|foot| foot.parameters.map(FiniteReal::get))
}

fn surface_jet(surface: &NurbsSurfaceRecord, uv: [f64; 2]) -> Option<(V3, [V3; 2])> {
    let [point, du, dv] = surface_sample::<true>(surface, uv)?;
    let weight = point[3];
    if weight == 0.0 {
        return None;
    }
    let at = [0, 1, 2].map(|axis| point[axis] / weight);
    let partial = |lane: [f64; 4]| [0, 1, 2].map(|axis| (lane[axis] - at[axis] * lane[3]) / weight);
    Some((at, [partial(du), partial(dv)]))
}

fn differenced_jet(
    surface: &NurbsSurfaceRecord,
    domain: ParamBox,
    uv: [f64; 2],
) -> Option<(V3, [V3; 2])> {
    let partial = |axis: usize| -> Option<V3> {
        let step = (domain[axis][1] - domain[axis][0]) * SURFACE_STEP;
        let (mut low, mut high) = (uv, uv);
        low[axis] = (uv[axis] - step).max(domain[axis][0]);
        high[axis] = (uv[axis] + step).min(domain[axis][1]);
        let (a, b) = (surface_point(surface, low)?, surface_point(surface, high)?);
        Some(scaled(sub(b, a), 1.0 / (high[axis] - low[axis])))
    };
    Some((surface_point(surface, uv)?, [partial(0)?, partial(1)?]))
}

fn on_edge(
    surface: &NurbsSurfaceRecord,
    pcurve: &NurbsCurveRecord<2>,
    curve: &NurbsCurveRecord<3>,
    range: [f64; 2],
    tolerance: f64,
    cached_seeds: Option<&std::sync::OnceLock<Option<super::nurbs::OwnedSeeds<3>>>>,
) -> bool {
    let build_seeds = || {
        let part = segment(curve, range[0], range[1]).or_else(|| Some(curve.clone()))?;
        let edge = super::nurbs::Nurbs::from_record(&part)?;
        edge.into_owned_seeds()
    };
    let owned_slot;
    let seeds = match cached_seeds {
        Some(lock) => match lock.get_or_init(build_seeds).as_ref() {
            Some(seeds) => seeds,
            None => return false,
        },
        None => {
            owned_slot = build_seeds();
            match owned_slot.as_ref() {
                Some(seeds) => seeds,
                None => return false,
            }
        }
    };
    let (Some(low), Some(high)) = (
        pcurve
            .order
            .checked_sub(1)
            .and_then(|at| pcurve.knots.get(at)),
        pcurve.knots.get(pcurve.points.len()),
    ) else {
        return false;
    };
    let spans = pcurve.points.len().max(ON_EDGE_SAMPLES);
    (0..spans).all(|index| {
        let fraction = (cadmpeg_core::convert::f64_from_index(index).unwrap_or(0.0)
            + ON_EDGE_OFFSET)
            / cadmpeg_core::convert::f64_from_index(spans).unwrap_or(1.0);
        let Some(point) = evaluate(pcurve, low + (high - low) * fraction)
            .and_then(|uv| surface_point(surface, uv))
        else {
            return false;
        };
        seeds.within(point, tolerance)
    })
}

fn projected_nurbs_pcurve(
    surface: &NurbsSurfaceRecord,
    guide: &NurbsCurveRecord<2>,
    curve: &NurbsCurveRecord<3>,
    range: [f64; 2],
    forward: bool,
    tolerance: TraceTolerance<'_>,
) -> Option<NurbsCurveRecord<2>> {
    let guide_domain = [
        *guide
            .order
            .checked_sub(1)
            .and_then(|at| guide.knots.get(at))?,
        *guide.knots.get(guide.points.len())?,
    ];
    let domain = surface_domain(surface)?;
    let forms = [surface.u_form, surface.v_form];
    let shift: [f64; 2] = std::array::from_fn(|axis| {
        let [low, high] = domain[axis];
        let (least, most) = guide.points.iter().fold(
            (f64::INFINITY, f64::NEG_INFINITY),
            |(least, most), point| (least.min(point[axis]), most.max(point[axis])),
        );
        if forms[axis] == Form::Open || high <= low {
            return 0.0;
        }
        let period = high - low;
        let shift = -((f64::midpoint(least, most) - low) / period).floor() * period;
        let overlap = |shift: f64| (most + shift).min(high) - (least + shift).max(low);
        if overlap(0.0) < -BOX_MARGIN * period && overlap(shift) > overlap(0.0) {
            shift
        } else {
            0.0
        }
    });
    let in_domain = |uv: [f64; 2]| -> [f64; 2] {
        std::array::from_fn(|axis| {
            if shift[axis] == 0.0 {
                uv[axis]
            } else {
                uv[axis] + shift[axis]
            }
        })
    };
    let image = |fraction: f64| {
        let t = if forward {
            range[0] + (range[1] - range[0]) * fraction
        } else {
            range[1] - (range[1] - range[0]) * fraction
        };
        let along = guide_domain[0] + (guide_domain[1] - guide_domain[0]) * fraction;
        project(
            surface,
            evaluate(curve, t)?,
            in_domain(evaluate(guide, along)?),
        )
    };
    traced(&image, 0.0, 1.0, tolerance)
}

const GUIDE_SAMPLES: usize = 32;
const SEARCH_CELLS: usize = 16;

fn grid_nearest(surface: &NurbsSurfaceRecord, point: V3) -> Option<[f64; 2]> {
    let [u, v] = surface_domain(surface)?;
    let cells = cadmpeg_core::convert::f64_from_index(SEARCH_CELLS)?;
    let mut best: Option<(f64, [f64; 2])> = None;
    for i in 0..=SEARCH_CELLS {
        for j in 0..=SEARCH_CELLS {
            let uv = [
                u[0] + (u[1] - u[0]) * cadmpeg_core::convert::f64_from_index(i)? / cells,
                v[0] + (v[1] - v[0]) * cadmpeg_core::convert::f64_from_index(j)? / cells,
            ];
            let gap = sub(surface_point(surface, uv)?, point);
            let distance = dot(gap, gap);
            if best.is_none_or(|(least, _)| distance < least) {
                best = Some((distance, uv));
            }
        }
    }
    best.map(|(_, uv)| uv)
}

fn closes(surface: &NurbsSurfaceRecord, axis: usize, tolerance: f64) -> bool {
    let gap = || {
        let ends = surface_domain(surface)?[axis];
        let fixed = [SurfaceParameterAxis::U, SurfaceParameterAxis::V][axis];
        let surface = surface.surface(1.0, [false; 2]).ok()?;
        let [low, high] = ends.map(|at| {
            nurbs_surface_isocurve(EvaluationAdmission::Standard, &surface, fixed, at)
                .ok()
                .flatten()
        });
        side_gap(low?.weighted_poles(), high?.weighted_poles())
    };
    gap().is_some_and(|gap| gap <= tolerance)
}

fn derived_guide(
    surface: &NurbsSurfaceRecord,
    curve: &NurbsCurveRecord<3>,
    range: [f64; 2],
    forward: bool,
    counterclockwise: bool,
    tolerance: f64,
) -> Option<NurbsCurveRecord<2>> {
    let count = cadmpeg_core::convert::f64_from_index(GUIDE_SAMPLES)?;
    let domain = surface_domain(surface)?;
    let closed = [0, 1].map(|axis| closes(surface, axis, tolerance));
    // A foot that stops at a parameter bound can belong to the other side of a seam.
    let seated = |point: V3, start: [f64; 2]| -> Option<[f64; 2]> {
        let gap = |uv: [f64; 2]| {
            let apart = sub(surface_point(surface, uv)?, point);
            Some(dot(apart, apart).sqrt())
        };
        let mut foot = project(surface, point, start)?;
        for axis in (0..2).filter(|axis| closed[*axis]) {
            let [low, high] = domain[axis];
            let mut across = foot;
            across[axis] = if foot[axis] <= low {
                high
            } else if foot[axis] >= high {
                low
            } else {
                continue;
            };
            let other = project(surface, point, across)?;
            if gap(other)? + tolerance < gap(foot)? {
                foot = other;
            }
        }
        Some(foot)
    };
    let mut points: Vec<[f64; 2]> = Vec::new();
    let sample = |index: usize| {
        let fraction = cadmpeg_core::convert::f64_from_index(index)? / count;
        let t = if forward {
            range[0] + (range[1] - range[0]) * fraction
        } else {
            range[1] - (range[1] - range[0]) * fraction
        };
        evaluate(curve, t)
    };
    for index in 0..=GUIDE_SAMPLES {
        let point = sample(index)?;
        let start = match points.last() {
            Some(previous) => *previous,
            // A start on a seam takes the side that the walk leaves it on.
            None => {
                let inward = sample(1)?;
                seated(inward, grid_nearest(surface, inward)?)?
            }
        };
        points.push(seated(point, start)?);
    }
    for axis in 0..2 {
        let other = usize::from(axis == 0);
        let width = (domain[axis][1] - domain[axis][0]).abs();
        let on_seam = points.iter().all(|point| {
            (point[axis] - domain[axis][0]).abs() <= BOX_MARGIN * width
                || (domain[axis][1] - point[axis]).abs() <= BOX_MARGIN * width
        });
        if !on_seam || !closed[axis] {
            continue;
        }
        let rising = points.last()?[other] > points.first()?[other];
        let high = if axis == 0 { rising } else { !rising };
        let side = if high == counterclockwise {
            domain[axis][1]
        } else {
            domain[axis][0]
        };
        for point in &mut points {
            point[axis] = side;
        }
    }
    let n = points.len();
    let last = n.checked_sub(1)?;
    let last_value = cadmpeg_core::convert::f64_from_index(last)?;
    let mut knots = vec![0.0, 0.0];
    for index in 1..last {
        knots.push(cadmpeg_core::convert::f64_from_index(index)? / last_value);
    }
    knots.extend([1.0, 1.0]);
    Some(NurbsCurveRecord {
        order: 2,
        weights: vec![1.0; points.len()],
        points,
        knots,
        form: Form::Open,
    })
}

fn is_untrimmed(brep: &Brep, oriented_edge: usize) -> bool {
    brep.oriented_edges
        .get(oriented_edge)
        .is_none_or(|record| record.pcurve.is_none())
}

pub(crate) fn derive_pcurves(brep: &mut Brep) -> usize {
    let tolerance = trace_tolerance(brep);
    let mut failed = 0_usize;
    for face in &brep.faces {
        let surface = match face.surface {
            (Catalog::Nurbs, index) => brep.nurbs_surfaces.get(index),
            _ => None,
        };
        for (position, loop_index) in face.loops.iter().enumerate() {
            let Some(loop_) = brep.loops.get(*loop_index) else {
                continue;
            };
            let Some(surface) = surface else {
                let count = loop_
                    .oriented_edges
                    .iter()
                    .filter(|index| is_untrimmed(brep, **index))
                    .count();
                if let Some(next) = failed.checked_add(count) {
                    failed = next;
                }
                continue;
            };
            let counterclockwise = (position == 0) == face.same_sense;
            for oriented_index in &loop_.oriented_edges {
                if !is_untrimmed(brep, *oriented_index) {
                    continue;
                }
                let traced = brep
                    .oriented_edges
                    .get(*oriented_index)
                    .and_then(|oriented| {
                        let edge = brep.edges.get(oriented.edge)?;
                        let Some((Catalog::Nurbs, curve)) = edge.curve else {
                            return None;
                        };
                        let curve = brep.nurbs_curves.get(curve)?;
                        let forward = oriented.orientation == edge.same_sense;
                        let guide = derived_guide(
                            surface,
                            curve,
                            edge.range,
                            forward,
                            counterclockwise,
                            brep.tolerance,
                        )?;
                        let tolerance = TraceTolerance {
                            parameters: tolerance,
                            on: Some((surface, brep.tolerance)),
                        };
                        projected_nurbs_pcurve(
                            surface, &guide, curve, edge.range, forward, tolerance,
                        )
                    });
                let Some(traced) = traced else {
                    if let Some(next) = failed.checked_add(1) {
                        failed = next;
                    }
                    continue;
                };
                let index = brep.nurbs_pcurves.len();
                brep.nurbs_pcurves.push(traced);
                if let Some(record) = brep.oriented_edges.get_mut(*oriented_index) {
                    record.pcurve = Some((Catalog::Nurbs, index));
                }
            }
        }
    }
    failed
}

fn trace_tolerance(brep: &Brep) -> f64 {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for point in brep.vertices.iter().chain(
        brep.nurbs_curves
            .iter()
            .flat_map(|curve| curve.points.iter()),
    ) {
        for axis in 0..3 {
            low[axis] = low[axis].min(point[axis]);
            high[axis] = high[axis].max(point[axis]);
        }
    }
    let diagonal = (0..3)
        .map(|axis| (high[axis] - low[axis]).powi(2))
        .sum::<f64>()
        .sqrt();
    if diagonal.is_finite() && diagonal > 1.0 {
        brep.tolerance / diagonal
    } else {
        brep.tolerance
    }
}

pub(crate) struct Converted {
    pub(crate) brep: Brep,
    pub(crate) trimmed: bool,
    pub(crate) unprojected_guides: usize,
}

pub(crate) fn nurbs_only(brep: &Brep) -> Result<Converted, String> {
    if brep.angle_scale != 1.0 {
        return Err("angular parameters are not in radians".to_owned());
    }
    let mut out = Brep {
        vertices: brep.vertices.clone(),
        loops: brep.loops.clone(),
        shells: brep.shells.clone(),
        solids: brep.solids.clone(),
        tolerance: brep.tolerance,
        angle_scale: 1.0,
        valid: brep.valid,
        ..Brep::default()
    };
    let convert_edge = |index: usize| -> Result<(EdgeRecord, NurbsCurveRecord<3>, bool), String> {
        let edge = &brep.edges[index];
        let Some(curve) = edge.curve else {
            let [start, end] = edge.vertices;
            let position = (start == end)
                .then(|| brep.vertices.get(start).copied())
                .flatten()
                .ok_or_else(|| format!("edge {index} has no curve"))?;
            return Ok((
                EdgeRecord {
                    curve: Some((Catalog::Nurbs, index)),
                    range: [0.0, 1.0],
                    same_sense: true,
                    ..edge.clone()
                },
                NurbsCurveRecord {
                    order: 2,
                    points: vec![position, position],
                    weights: vec![1.0, 1.0],
                    knots: vec![0.0, 0.0, 1.0, 1.0],
                    form: Form::Open,
                },
                true,
            ));
        };
        let [start, end] = edge.range;
        let (mut record, map) = curve_nurbs(brep, curve, start, end)?;
        let mut range = [map.apply(start), map.apply(end)];
        let domain = [
            record
                .order
                .checked_sub(1)
                .and_then(|at| record.knots.get(at))
                .copied(),
            record.knots.get(record.points.len()).copied(),
        ];
        if domain != [Some(range[0]), Some(range[1])] {
            if let Some(part) = segment(&record, range[0], range[1]) {
                record = part;
            }
        }
        if !edge.same_sense {
            let turned = reflected_knots(&range, knot_ends(&record.knots));
            range = [turned[0], turned[1]];
            record = reversed(&record);
        }
        let mut written = edge.clone();
        written.curve = Some((Catalog::Nurbs, index));
        written.range = range;
        written.same_sense = true;
        Ok((written, record, false))
    };
    let mut degenerate = Vec::new();
    let edge_results = Schedule::default()
        .when(brep.edges.len() >= 256)
        .map(brep.edges.len(), convert_edge);
    for (index, item) in edge_results.into_iter().enumerate() {
        let (written, record, is_degenerate) = item?;
        out.edges.push(written);
        out.nurbs_curves.push(record);
        if is_degenerate {
            degenerate.push(index);
        }
    }
    let tolerance = trace_tolerance(&out);
    let mut maps = Vec::new();
    let mut turns = vec![[0.0; 2]; brep.oriented_edges.len()];
    let convert_face = |index: usize| {
        let face = &brep.faces[index];
        let (surface, joined) = match face.surface {
            (Catalog::Nurbs, surface) => (
                Surface {
                    record: brep
                        .nurbs_surfaces
                        .get(surface)
                        .cloned()
                        .ok_or_else(|| format!("no NURBS surface {surface}"))?,
                    maps: [ParamMap::Identity, ParamMap::Identity],
                },
                Vec::new(),
            ),
            (Catalog::Analytic, surface) => {
                let record = brep
                    .analytic_surfaces
                    .get(surface)
                    .ok_or_else(|| format!("no analytic surface {surface}"))?;
                analytic_surface(brep, index, record, &out, tolerance)?
            }
        };
        if !surface.record.points.iter().all(|point| finite(*point)) {
            return Err(format!("the surface of face {index} is not finite"));
        }
        let mut written = face.clone();
        written.surface = (Catalog::Nurbs, index);
        Ok((written, surface, face.surface, joined))
    };
    let face_results = Schedule::default()
        .when(brep.faces.len() >= 128)
        .map(brep.faces.len(), convert_face);
    for item in face_results {
        let (written, surface, orig_surface, joined) = item?;
        for (oriented, shift) in joined {
            if let Some(slot) = turns.get_mut(oriented) {
                *slot = shift;
            }
        }
        out.faces.push(written);
        out.nurbs_surfaces.push(surface.record);
        maps.push((orig_surface, surface.maps));
    }
    let mut pcurves = Vec::new();
    let mut trimmed = true;
    let mut owners = vec![None; brep.oriented_edges.len()];
    for (face, record) in brep.faces.iter().enumerate() {
        let uses = record
            .loops
            .iter()
            .filter_map(|loop_| brep.loops.get(*loop_))
            .flat_map(|loop_| &loop_.oriented_edges);
        for oriented in uses {
            if let Some(owner @ None) = owners.get_mut(*oriented) {
                *owner = Some(face);
            }
        }
    }
    let mut degenerate_uses: HashMap<usize, Vec<usize>> = degenerate
        .iter()
        .map(|index| (*index, Vec::new()))
        .collect();
    if !degenerate.is_empty() {
        for (at, oriented) in brep.oriented_edges.iter().enumerate() {
            if let Some(uses) = degenerate_uses.get_mut(&oriented.edge) {
                uses.push(at);
            }
        }
    }
    for index in &degenerate {
        let uses = degenerate_uses.get(index).map_or(&[][..], Vec::as_slice);
        if !stays_at_vertex(brep, &out, &maps, &owners, tolerance, (*index, uses)) {
            return Err(format!("edge {index} has no curve"));
        }
    }
    let first_missing = std::sync::atomic::AtomicUsize::new(usize::MAX);
    let edge_seeds: Vec<std::sync::OnceLock<Option<super::nurbs::OwnedSeeds<3>>>> =
        (0..out.edges.len())
            .map(|_| std::sync::OnceLock::new())
            .collect();
    let pcurve = |oriented: usize| {
        if oriented > first_missing.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        let mapped = owners[oriented].and_then(|face| {
            oriented_pcurve(
                brep,
                &out,
                &maps,
                &turns,
                tolerance,
                (oriented, face),
                &edge_seeds,
            )
        });
        if mapped.is_none() {
            first_missing.fetch_min(oriented, std::sync::atomic::Ordering::Relaxed);
        }
        mapped
    };
    let mapped = Schedule::default().map(owners.len(), pcurve);
    let mut untrimmed = None;
    let mut unprojected_guides = 0_usize;
    for (oriented, mapped) in mapped.into_iter().enumerate() {
        match mapped {
            Some((curve, kept)) => {
                if let Some(next) = unprojected_guides.checked_add(usize::from(kept)) {
                    unprojected_guides = next;
                }
                pcurves.push(curve);
            }
            None => {
                trimmed = false;
                untrimmed = Some(oriented);
                break;
            }
        }
    }
    if let (Some(oriented), Some(index)) = (untrimmed, degenerate.first()) {
        let edge = brep
            .oriented_edges
            .get(oriented)
            .map_or(oriented, |use_| use_.edge);
        return Err(format!(
            "oriented edge {oriented} of edge {edge} has no trim curve, so the degenerate edge {index} has no pole"
        ));
    }
    for (index, oriented) in brep.oriented_edges.iter().enumerate() {
        let mut written = oriented.clone();
        written.pcurve = trimmed.then_some((Catalog::Nurbs, index));
        out.oriented_edges.push(written);
    }
    if trimmed {
        out.nurbs_pcurves = pcurves;
        wind(&mut out);
    }
    let bare = out.faces.iter().map(|face| face.loops.is_empty());
    let bare = bare.enumerate().filter(|(_, bare)| *bare);
    let bare = bare.map(|(face, _)| face).collect::<Vec<_>>();
    if !bare.is_empty() {
        let mut grid = PointGrid::of(out.tolerance, out.vertices.iter().copied());
        for face in bare {
            let first = out.edges.len();
            boundary_loop(&mut out, &mut grid, face, trimmed, false)?;
            let turns = matches!(brep.faces[face].surface, (Catalog::Analytic, surface)
            if !matches!(
                brep.analytic_surfaces[surface].kind,
                SurfaceKind::Extrusion | SurfaceKind::Revolution
            ));
            if turns {
                start_in_first_turn(&mut out, first);
            }
        }
    }
    Ok(Converted {
        brep: out,
        trimmed,
        unprojected_guides: if trimmed { unprojected_guides } else { 0 },
    })
}

/// Whether edge `index` of `brep`, which has no curve and one vertex at both
/// ends and whose oriented edges are `uses`, is degenerate (spec §17.2): it has at least one oriented edge, and
/// the pcurve of each one maps to within the B-rep tolerance, or the edge's
/// when that is larger, of the vertex on the surface of its face, by
/// [`on_pole_circle`] on a sphere or cone and by [`on_collapsed_side`] on a
/// NURBS surface.
fn stays_at_vertex(
    brep: &Brep,
    out: &Brep,
    maps: &[((Catalog, usize), [ParamMap; 2])],
    owners: &[Option<usize>],
    tolerance: f64,
    (index, uses): (usize, &[usize]),
) -> bool {
    let Some(edge) = brep.edges.get(index) else {
        return false;
    };
    let Some(vertex) = brep.vertices.get(edge.vertices[0]).copied() else {
        return false;
    };
    let reach = edge.tolerance.unwrap_or(0.0).max(brep.tolerance);
    if uses.is_empty() {
        return false;
    }
    uses.iter().all(|at| {
        let stays = || {
            let oriented = brep.oriented_edges.get(*at)?;
            let face = owners.get(*at).copied().flatten()?;
            let curve = match oriented.pcurve? {
                (Catalog::Nurbs, pcurve) => brep.nurbs_pcurves.get(pcurve)?.clone(),
                (Catalog::Analytic, pcurve) => {
                    analytic_pcurve(brep.analytic_pcurves.get(pcurve)?).ok()?.0
                }
            };
            match brep.faces.get(face)?.surface {
                (Catalog::Analytic, surface) => Some(on_pole_circle(
                    brep.analytic_surfaces.get(surface)?,
                    &curve,
                    vertex,
                    reach,
                )),
                (Catalog::Nurbs, _) => {
                    let (_, surface_maps) = maps.get(face)?;
                    let tolerance = TraceTolerance::in_parameters(tolerance);
                    let curve = mapped_pcurve(&curve, surface_maps, tolerance)?;
                    Some(on_collapsed_side(
                        out.nurbs_surfaces.get(face)?,
                        &curve,
                        vertex,
                        reach,
                    ))
                }
            }
        };
        stays() == Some(true)
    })
}

fn on_pole_circle(
    surface: &AnalyticSurface,
    curve: &NurbsCurveRecord<2>,
    vertex: V3,
    reach: f64,
) -> bool {
    let Some(v) = curve.points.first().map(|point| point[1]) else {
        return false;
    };
    if !curve.weights.iter().all(|weight| *weight > 0.0)
        || !curve.points.iter().all(|point| point[1] == v)
    {
        return false;
    }
    let (origin, _, _, axis) = axes(&surface.frame);
    let Some(radius) = surface.params.first().copied() else {
        return false;
    };
    let (center, ring) = match surface.kind {
        SurfaceKind::Sphere => {
            let (sin, cos) = v.portable_sin_cos();
            (
                add(origin, scaled(axis, radius * sin)),
                (radius * cos).abs(),
            )
        }
        SurfaceKind::Cone => {
            let Some(angle) = surface.params.get(1).copied() else {
                return false;
            };
            (
                add(origin, scaled(axis, v)),
                (radius + v * angle.portable_tan()).abs(),
            )
        }
        _ => return false,
    };
    let gap = sub(center, vertex);
    ring + dot(gap, gap).sqrt() <= reach
}

fn on_collapsed_side(
    surface: &NurbsSurfaceRecord,
    curve: &NurbsCurveRecord<2>,
    vertex: V3,
    reach: f64,
) -> bool {
    let Some(first) = curve.points.first() else {
        return false;
    };
    if !curve.weights.iter().all(|weight| *weight > 0.0) {
        return false;
    }
    let knots = [&surface.u_knots, &surface.v_knots];
    let orders = [surface.u_order, surface.v_order];
    let counts = [surface.u_count, surface.v_count];
    let domain = |axis: usize| {
        Some([
            *knots[axis].get(orders[axis].checked_sub(1)?)?,
            *knots[axis].get(counts[axis])?,
        ])
    };
    let clamped = |axis: usize, at: f64| {
        let ends = [
            knots[axis].get(..orders[axis]),
            knots[axis].get(counts[axis]..),
        ];
        ends.into_iter()
            .map(|end| end.is_some_and(|end| end.iter().all(|knot| *knot == at)))
            .collect::<Vec<bool>>()
    };
    (0..2).any(|axis| {
        let other = usize::from(axis == 0);
        let value = first[axis];
        let (Some(span), Some(across)) = (domain(axis), domain(other)) else {
            return false;
        };
        let held = curve.points.iter().all(|point| {
            point[axis] == value && across[0] <= point[other] && point[other] <= across[1]
        });
        let ends = clamped(axis, value);
        let row = match (value == span[0] && ends[0], value == span[1] && ends[1]) {
            (true, _) => 0,
            (false, true) => match counts[axis].checked_sub(1) {
                Some(row) => row,
                None => return false,
            },
            (false, false) => return false,
        };
        held && (0..counts[other]).all(|step| {
            let at = if axis == 0 {
                row.checked_mul(surface.v_count)
                    .and_then(|base| base.checked_add(step))
            } else {
                step.checked_mul(surface.v_count)
                    .and_then(|base| base.checked_add(row))
            };
            let Some(at) = at else {
                return false;
            };
            match (surface.points.get(at), surface.weights.get(at)) {
                (Some(point), Some(weight)) if *weight > 0.0 => {
                    let gap = sub(*point, vertex);
                    dot(gap, gap).sqrt() <= reach
                }
                _ => false,
            }
        })
    })
}

fn oriented_pcurve(
    brep: &Brep,
    out: &Brep,
    maps: &[((Catalog, usize), [ParamMap; 2])],
    turns: &[[f64; 2]],
    tolerance: f64,
    (index, face): (usize, usize),
    edge_seeds: &[std::sync::OnceLock<Option<super::nurbs::OwnedSeeds<3>>>],
) -> Option<(NurbsCurveRecord<2>, bool)> {
    let oriented = brep.oriented_edges.get(index)?;
    let (carrier, surface_maps) = maps.get(face)?;
    let tolerance = TraceTolerance {
        parameters: tolerance,
        on: out
            .nurbs_surfaces
            .get(face)
            .map(|surface| (surface, out.tolerance)),
    };
    let plane = matches!(carrier, (Catalog::Analytic, index)
        if brep.analytic_surfaces.get(*index).is_some_and(|surface| surface.kind == SurfaceKind::Plane));
    // `derive_pcurves` serves the NURBS carriers; a curved analytic face with no
    // pcurve takes one from its edge on the converted surface.
    if oriented.pcurve.is_none() && !plane {
        let record = brep.faces.get(face)?;
        let position = record.loops.iter().position(|loop_| {
            brep.loops
                .get(*loop_)
                .is_some_and(|loop_| loop_.oriented_edges.contains(&index))
        })?;
        let surface = out.nurbs_surfaces.get(face)?;
        let edge_curve = out.nurbs_curves.get(oriented.edge)?;
        let range = out.edges.get(oriented.edge)?.range;
        let guide = derived_guide(
            surface,
            edge_curve,
            range,
            oriented.orientation,
            (position == 0) == record.same_sense,
            out.tolerance,
        )?;
        return projected_nurbs_pcurve(
            surface,
            &guide,
            edge_curve,
            range,
            oriented.orientation,
            tolerance,
        )
        .map(|curve| (curve, false));
    }
    let curve = match oriented.pcurve {
        Some((Catalog::Nurbs, pcurve)) => brep.nurbs_pcurves.get(pcurve)?.clone(),
        Some((Catalog::Analytic, pcurve)) => {
            analytic_pcurve(brep.analytic_pcurves.get(pcurve)?).ok()?.0
        }
        None => planar_pcurve(brep, *carrier, oriented, out, tolerance)?,
    };
    let collapsed_edge = out.edges.get(oriented.edge).is_some_and(|edge| {
        let [start, end] = edge.vertices;
        start == end
            && edge.curve.is_some_and(|(_, curve)| {
                out.nurbs_curves
                    .get(curve)
                    .is_some_and(|curve| curve.collapsed(out.tolerance))
            })
    });
    if collapsed_edge {
        return mapped_pcurve(&curve, surface_maps, tolerance).map(|curve| (curve, false));
    }
    let revolved = match carrier {
        (Catalog::Analytic, index) => brep.analytic_surfaces.get(*index).filter(|surface| {
            matches!(
                surface.kind,
                SurfaceKind::Cylinder
                    | SurfaceKind::Cone
                    | SurfaceKind::Sphere
                    | SurfaceKind::Torus
            )
        }),
        (Catalog::Nurbs, _) => None,
    };
    let edge_curve = out.nurbs_curves.get(oriented.edge)?;
    let range = out.edges.get(oriented.edge)?.range;
    match revolved {
        Some(surface) => projected_pcurve(
            surface,
            &match turns.get(index).copied() {
                Some(shift) if shift != [0.0; 2] => NurbsCurveRecord {
                    points: shifted(&curve.points, shift),
                    ..curve
                },
                _ => curve,
            },
            edge_curve,
            range,
            oriented.orientation,
            surface_maps,
            tolerance,
        )
        .map(|curve| (curve, false)),
        None if plane => mapped_pcurve(&curve, surface_maps, tolerance).map(|curve| (curve, false)),
        None => {
            let guide = mapped_pcurve(&curve, surface_maps, tolerance)?;
            let surface = out.nurbs_surfaces.get(face)?;
            if on_edge(
                surface,
                &guide,
                edge_curve,
                range,
                out.tolerance,
                edge_seeds.get(oriented.edge),
            ) {
                return Some((guide, false));
            }
            Some(
                match projected_nurbs_pcurve(
                    surface,
                    &guide,
                    edge_curve,
                    range,
                    oriented.orientation,
                    tolerance,
                ) {
                    Some(projected) => (projected, false),
                    None => (guide, true),
                },
            )
        }
    }
}

pub(crate) fn natural_corners([u, v]: ParamBox) -> [[f64; 2]; 4] {
    [[u[0], v[0]], [u[1], v[0]], [u[1], v[1]], [u[0], v[1]]]
}

fn boundary_curves(
    surface: &NurbsSurfaceRecord,
    [u, v]: ParamBox,
) -> Option<[NurbsCurveRecord<3>; 4]> {
    let periodic = [
        surface.u_form == Form::Periodic,
        surface.v_form == Form::Periodic,
    ];
    let nurbs = surface
        .surface(1.0, periodic)
        .or_else(|_| surface.surface(1.0, [false; 2]))
        .ok()?;
    let mut out = Vec::with_capacity(4);
    for (fixed, at) in [
        (SurfaceParameterAxis::V, v[0]),
        (SurfaceParameterAxis::U, u[1]),
        (SurfaceParameterAxis::V, v[1]),
        (SurfaceParameterAxis::U, u[0]),
    ] {
        let curve = nurbs_surface_isocurve(EvaluationAdmission::Standard, &nurbs, fixed, at)
            .ok()
            .flatten()?;
        let (points, weights): (Vec<_>, Vec<_>) = curve
            .weighted_poles()
            .map(|(p, w)| ([p.x, p.y, p.z], w))
            .unzip();
        out.push(NurbsCurveRecord {
            order: usize::try_from(curve.degree()).ok()?.checked_add(1)?,
            points,
            weights,
            knots: curve.knots().to_vec(),
            form: if curve.periodic() {
                Form::Periodic
            } else {
                Form::Open
            },
        });
    }
    out.try_into().ok()
}

pub(crate) fn natural_boundary_brep(
    surface: &NurbsSurfaceRecord,
    same_sense: bool,
) -> Result<Brep, String> {
    let mut brep = Brep {
        nurbs_surfaces: vec![surface.clone()],
        faces: vec![super::FaceRecord {
            loops: Vec::new(),
            surface: (Catalog::Nurbs, 0),
            same_sense,
            id: 0,
        }],
        shells: vec![super::ShellRecord {
            faces: vec![0],
            closed: false,
        }],
        tolerance: super::DEFAULT_TOLERANCE,
        angle_scale: 1.0,
        valid: true,
        ..Brep::default()
    };
    let mut grid = PointGrid::new(brep.tolerance);
    boundary_loop(&mut brep, &mut grid, 0, true, true)?;
    Ok(brep)
}

/// The start of `range` moved into the first turn, and the end with it.
pub(crate) fn first_turn(range: [f64; 2]) -> [f64; 2] {
    let turns = (range[0] / std::f64::consts::TAU).floor();
    range.map(|value| value - turns * std::f64::consts::TAU)
}

/// Starts each arc of `brep` from edge `first` on in the first turn.
fn start_in_first_turn(brep: &mut Brep, first: usize) {
    for edge in &mut brep.edges[first..] {
        let Some((Catalog::Nurbs, curve)) = edge.curve else {
            continue;
        };
        let curve = &mut brep.nurbs_curves[curve];
        if curve.order > 2 {
            let moved = first_turn(edge.range)[0] - edge.range[0];
            edge.range = edge.range.map(|value| value + moved);
            for knot in &mut curve.knots {
                *knot += moved;
            }
        }
    }
}

fn boundary_loop(
    brep: &mut Brep,
    grid: &mut PointGrid<V3, 3>,
    face: usize,
    trimmed: bool,
    keep_poles: bool,
) -> Result<(), String> {
    let refused = || format!("face {face} has no loop and no natural boundary");
    let surface = brep.nurbs_surfaces.get(face).cloned().ok_or_else(refused)?;
    let domain = surface_domain(&surface).ok_or_else(refused)?;
    let tolerance = brep.tolerance;
    let curves = boundary_curves(&surface, domain).ok_or_else(refused)?;
    let ranges: [[f64; 2]; 4] = std::array::from_fn(|side| {
        let curve = &curves[side];
        curve
            .order
            .checked_sub(1)
            .and_then(|at| curve.knots.get(at))
            .zip(curve.knots.get(curve.points.len()))
            .map_or([0.0, 0.0], |(low, high)| [*low, *high])
    });
    let same_sense = brep.faces[face].same_sense;
    let collapsed = std::array::from_fn(|side| curves[side].collapsed(tolerance));
    let same = std::array::from_fn(|side| {
        side.checked_add(2)
            .and_then(|other| curves.get(other))
            .is_some_and(|other| curves[side].same_side(other, tolerance))
    });
    let boundary = NaturalBoundary::new(collapsed, same, same_sense);
    let corner_points: [V3; 4] = [
        evaluate(&curves[0], ranges[0][0]).ok_or_else(refused)?,
        evaluate(&curves[0], ranges[0][1]).ok_or_else(refused)?,
        evaluate(&curves[2], ranges[2][1]).ok_or_else(refused)?,
        evaluate(&curves[2], ranges[2][0]).ok_or_else(refused)?,
    ];
    for index in 0..4_usize {
        for other in index.checked_add(1).unwrap_or(4)..4_usize {
            let gap = sub(corner_points[index], corner_points[other]);
            if boundary.corner(index) != boundary.corner(other) && dot(gap, gap).sqrt() <= tolerance
            {
                return Err(format!("face {face} has coinciding boundary corners"));
            }
        }
    }
    let mut vertex = |brep: &mut Brep, point: V3| -> usize {
        let number = grid.weld(point);
        if number == brep.vertices.len() {
            brep.vertices.push(point);
        }
        number
    };
    let mut edges: [Option<usize>; 4] = [None; 4];
    let corners = natural_corners(domain);
    let mut oriented = Vec::new();
    let mut poles: Vec<(Option<usize>, usize, Option<Reference>)> = Vec::new();
    for used in boundary.sides() {
        if collapsed[used.side] && !keep_poles {
            continue;
        }
        let pcurve = trimmed.then(|| {
            let mut points = SIDE_CORNERS[used.side].map(|corner| corners[corner]);
            if !used.forward {
                points.reverse();
            }
            let pcurve_id = brep.nurbs_pcurves.len();
            brep.nurbs_pcurves.push(NurbsCurveRecord {
                order: 2,
                points: points.to_vec(),
                weights: vec![1.0, 1.0],
                knots: vec![0.0, 0.0, 1.0, 1.0],
                form: Form::Open,
            });
            (Catalog::Nurbs, pcurve_id)
        });
        if collapsed[used.side] {
            let point = evaluate(&curves[used.side], ranges[used.side][0]).ok_or_else(refused)?;
            poles.push((oriented.len().checked_sub(1), vertex(brep, point), pcurve));
            continue;
        }
        let edge = if let Some(seam) = edges[used.edge] {
            seam
        } else {
            let [start_corner, end_corner] = SIDE_CORNERS[used.edge];
            let start = vertex(brep, corner_points[start_corner]);
            let end = vertex(brep, corner_points[end_corner]);
            let curve_id = brep.nurbs_curves.len();
            brep.nurbs_curves.push(curves[used.edge].clone());
            let edge_id = brep.edges.len();
            brep.edges.push(super::EdgeRecord {
                vertices: [start, end],
                curve: Some((Catalog::Nurbs, curve_id)),
                range: ranges[used.edge],
                same_sense: true,
                tolerance: None,
            });
            *edges[used.edge].insert(edge_id)
        };
        let oriented_id = brep.oriented_edges.len();
        brep.oriented_edges.push(super::OrientedEdgeRecord {
            edge,
            orientation: used.forward,
            pcurve,
        });
        oriented.push(oriented_id);
    }
    let loop_record = if oriented.is_empty() {
        let Some((_, vertex, _)) = poles.first() else {
            return Err(refused());
        };
        super::LoopRecord {
            oriented_edges: Vec::new(),
            vertex: Some(*vertex),
            poles: Vec::new(),
        }
    } else {
        let last = oriented.len().checked_sub(1).ok_or_else(refused)?;
        super::LoopRecord {
            oriented_edges: oriented,
            vertex: None,
            poles: poles
                .into_iter()
                .map(|(after, vertex, pcurve)| super::PoleRecord {
                    after: after.unwrap_or(last),
                    vertex,
                    pcurve,
                })
                .collect(),
        }
    };
    let loop_index = brep.loops.len();
    brep.loops.push(loop_record);
    brep.faces[face].loops.push(loop_index);
    Ok(())
}

fn winding(brep: &Brep, loop_: &super::LoopRecord) -> Option<f64> {
    let mut points: Vec<Point2> = Vec::new();
    for oriented in &loop_.oriented_edges {
        let (_, pcurve) = brep.oriented_edges.get(*oriented)?.pcurve?;
        points.extend(
            brep.nurbs_pcurves
                .get(pcurve)?
                .points
                .iter()
                .map(|[u, v]| Point2::new(*u, *v)),
        );
    }
    let (first, last) = (*points.first()?, *points.last()?);
    let extent = points
        .iter()
        .flat_map(|point| [point.u, point.v])
        .fold(0.0_f64, |most, value| most.max(value.abs()))
        .max(1.0);
    if (first.u - last.u).portable_hypot(first.v - last.v) > BOX_MARGIN * extent {
        return None;
    }
    polygon_area_twice(&points).map(FiniteReal::get)
}

/// Reverses each loop of seam pairs only whose pcurves close and wind
/// against its role: an outer loop counterclockwise and an inner loop
/// clockwise, seen from the face's outward normal.
fn wind(brep: &mut Brep) {
    let mut flips = Vec::new();
    for face in &brep.faces {
        for (position, loop_index) in face.loops.iter().enumerate() {
            let Some(record) = brep.loops.get(*loop_index) else {
                continue;
            };
            let mut edges: Vec<usize> = record
                .oriented_edges
                .iter()
                .filter_map(|oriented| brep.oriented_edges.get(*oriented).map(|record| record.edge))
                .collect();
            edges.sort_unstable();
            let seams_only =
                !edges.is_empty() && edges.chunk_by(|a, b| a == b).all(|group| group.len() == 2);
            if !seams_only {
                continue;
            }
            let Some(area) = winding(brep, record) else {
                continue;
            };
            let outer = position == 0;
            let positive = outer == face.same_sense;
            if area != 0.0 && (area > 0.0) != positive {
                flips.push(*loop_index);
            }
        }
    }
    for loop_index in flips {
        let Some(record) = brep.loops.get_mut(loop_index) else {
            continue;
        };
        record.oriented_edges.reverse();
        for oriented in record.oriented_edges.clone() {
            if let Some(edge) = brep.oriented_edges.get_mut(oriented) {
                edge.orientation = !edge.orientation;
                if let Some((_, pcurve)) = edge.pcurve {
                    if let Some(curve) = brep.nurbs_pcurves.get_mut(pcurve) {
                        *curve = reversed(curve);
                    }
                }
            }
        }
    }
}

fn planar_pcurve(
    brep: &Brep,
    carrier: Reference,
    oriented: &super::OrientedEdgeRecord,
    converted: &Brep,
    tolerance: TraceTolerance<'_>,
) -> Option<NurbsCurveRecord<2>> {
    let (Catalog::Analytic, index) = carrier else {
        return None;
    };
    let surface = brep.analytic_surfaces.get(index)?;
    if surface.kind != SurfaceKind::Plane {
        return None;
    }
    let (origin, x_axis, y_axis, z_axis) = axes(&surface.frame);
    let curve = converted.nurbs_curves.get(oriented.edge)?;
    let range = converted.edges.get(oriented.edge)?.range;
    let project = |point: V3| {
        [
            dot(sub(point, origin), x_axis),
            dot(sub(point, origin), y_axis),
        ]
    };
    let plane_allowance = converted
        .tolerance
        .max(cadmpeg_ir::units::COINCIDENCE_TOLERANCE);
    let in_plane = |point: V3| {
        let distance = dot(sub(point, origin), z_axis).abs();
        distance.is_finite() && distance <= plane_allowance
    };
    let domain = [
        *curve
            .order
            .checked_sub(1)
            .and_then(|at| curve.knots.get(at))?,
        *curve.knots.get(curve.points.len())?,
    ];
    let projected = if range == domain {
        if !curve.points.iter().all(|point| in_plane(*point)) {
            return None;
        }
        NurbsCurveRecord {
            order: curve.order,
            points: curve.points.iter().map(|point| project(*point)).collect(),
            weights: curve.weights.clone(),
            knots: curve.knots.clone(),
            form: curve.form,
        }
    } else {
        let off_plane = std::cell::Cell::new(false);
        let traced = traced(
            &|t| {
                let point = evaluate(curve, t)?;
                if !in_plane(point) {
                    off_plane.set(true);
                    return None;
                }
                Some(project(point))
            },
            range[0],
            range[1],
            tolerance,
        )?;
        if off_plane.get() {
            return None;
        }
        traced
    };
    Some(if oriented.orientation {
        projected
    } else {
        reversed(&projected)
    })
}

#[cfg(test)]
mod tests;
