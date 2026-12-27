// SPDX-License-Identifier: Apache-2.0
//! The edges of the curved faces as curves in the parameters of the surfaces.

use std::collections::BTreeMap;

use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::revolved::RevolvedForm;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::topology::Sense;
use cadmpeg_tessellate::{BoundaryTrace, DerivedPcurve, Options, Tessellator};

const EPS_LINE: f64 = 1e-9;
const EPS_DOMAIN: f64 = 1e-6;
const SAMPLE_ANGLE: f64 = 0.35;

type Uv = [f64; 2];

/// The image of an edge on a surface: a B-spline whose parameter runs from
/// zero to one along the edge.
#[derive(Debug, Clone)]
pub(super) struct Image {
    pub(super) degree: usize,
    pub(super) points: Vec<Uv>,
    pub(super) knots: Vec<f64>,
    /// The largest distance between the edge and its image on the surface.
    pub(super) deviation: f64,
}

/// The images by the coedges.
pub(super) type Images = BTreeMap<String, Image>;

/// The image of every coedge on a curved face that has one, and each face whose
/// boundary has none, with the reason.
pub(super) fn images(ctx: &DecodeContext<'_>, ir: &CadIr) -> (Images, Vec<(String, String)>) {
    let solved: BTreeMap<_, _> = ir
        .geometry
        .surfaces
        .iter()
        .filter_map(|surface| Some((surface.id.as_str(), surface.geometry.solved()?)))
        .collect();
    let faces: Vec<_> = ir
        .geometry
        .faces
        .iter()
        .filter_map(|face| {
            let surface = *solved.get(face.surface.as_str())?;
            (!matches!(surface, SolvedSurfaceGeometry::Plane(_))).then_some((face, surface))
        })
        .collect();
    let senses: BTreeMap<_, _> = ir
        .geometry
        .coedges
        .iter()
        .map(|coedge| (coedge.id.as_str(), coedge.sense))
        .collect();
    let tolerance = ir.tolerances.linear.get().max(EPS_DOMAIN);
    let options = Options {
        angle: SAMPLE_ANGLE,
        pcurve_tolerance: Some(tolerance / 2.0),
        ..Options::default()
    };
    let ids: Vec<_> = faces.iter().map(|(face, _)| &face.id).collect();
    let traced = Tessellator::new(ir, options)
        .within(EvaluationAdmission::Write(ctx))
        .boundaries(&ids);
    let mut images = Images::new();
    let mut refused = Vec::new();
    for ((face, surface), loops) in faces.iter().zip(traced) {
        let mut loops = match loops {
            Ok(loops) => loops,
            Err(refusal) => {
                refused.push((face.id.to_string(), refusal.reason().to_owned()));
                continue;
            }
        };
        if RevolvedForm::of(surface).is_some() {
            for traces in &mut loops {
                face_side(traces, face.sense == Sense::Forward);
            }
        }
        settle(surface, &mut loops);
        for trace in loops.into_iter().flatten() {
            let along = senses.get(trace.coedge.as_str()) != Some(&Sense::Reversed);
            let id = trace.coedge.as_str().to_owned();
            if let Some(image) = image(trace, along) {
                images.insert(id, image);
            }
        }
    }
    (images, refused)
}

fn area(traces: &[BoundaryTrace]) -> f64 {
    let points: Vec<_> = traces.iter().flat_map(|trace| &trace.uv).collect();
    let sum: f64 = (0..points.len())
        .map(|k| {
            let (a, b) = (points[k], points[(k + 1) % points.len()]);
            a[0].mul_add(b[1], -(b[0] * a[1]))
        })
        .sum();
    sum / 2.0
}

/// Puts a loop that passes two poles around its face, which lies on the left
/// of the loop where `left`. The angle turns freely at a pole, so the two
/// halves of such a loop can lie a turn apart.
fn face_side(traces: &mut [BoundaryTrace], left: bool) {
    let poles: Vec<_> = (0..traces.len())
        .filter(|at| traces[*at].params.is_empty())
        .collect();
    let [first, second] = poles[..] else {
        return;
    };
    let sign = if left { 1.0 } else { -1.0 };
    if area(traces) * sign > 0.0 {
        return;
    }
    let mut best: Option<Vec<BoundaryTrace>> = None;
    for turn in [std::f64::consts::TAU, -std::f64::consts::TAU] {
        let mut moved = traces.to_vec();
        shift(&mut moved[first + 1..second], 0, turn);
        if let Some(end) = moved[first].uv.last_mut() {
            end[0] += turn;
        }
        if let Some(start) = moved[second].uv.first_mut() {
            start[0] += turn;
        }
        let size = area(&moved) * sign;
        if size > 0.0 && best.as_ref().is_none_or(|best| size < area(best) * sign) {
            best = Some(moved);
        }
    }
    if let Some(best) = best {
        traces.clone_from_slice(&best);
    }
}

/// The start and the length of the domain that repeats along each parameter.
fn domains(surface: &SolvedSurfaceGeometry) -> [Option<Uv>; 2] {
    let turn = Some([0.0, std::f64::consts::TAU]);
    let span = |knots: &[f64], degree: usize| {
        let (low, high) = (
            *knots.get(degree)?,
            *knots.get(knots.len().checked_sub(degree + 1)?)?,
        );
        (high > low).then_some([low, high - low])
    };
    match surface {
        SolvedSurfaceGeometry::Cylinder(_)
        | SolvedSurfaceGeometry::Cone(_)
        | SolvedSurfaceGeometry::Sphere(_) => [turn, None],
        SolvedSurfaceGeometry::Torus(_) => [turn, turn],
        SolvedSurfaceGeometry::Nurbs(nurbs) => [
            span(nurbs.u_knots().as_slice(), index_from_u32(nurbs.u_degree())),
            span(nurbs.v_knots().as_slice(), index_from_u32(nurbs.v_degree())),
        ],
        _ => [None, None],
    }
}

fn bounds(traces: &[BoundaryTrace], axis: usize) -> Uv {
    traces
        .iter()
        .flat_map(|trace| &trace.uv)
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], uv| {
            [low.min(uv[axis]), high.max(uv[axis])]
        })
}

fn shift(traces: &mut [BoundaryTrace], axis: usize, by: f64) {
    if by == 0.0 {
        return;
    }
    for trace in traces {
        for uv in &mut trace.uv {
            uv[axis] += by;
        }
        if let Some(DerivedPcurve { control_points, .. }) = &mut trace.derived {
            for uv in control_points {
                uv[axis] += by;
            }
        }
    }
}

/// Moves the loops of a face by whole periods, the widest into the domain of
/// the surface and the others into it.
fn settle(surface: &SolvedSurfaceGeometry, loops: &mut [Vec<BoundaryTrace>]) {
    let size = |traces: &Vec<BoundaryTrace>| {
        let [u, v] = [0, 1].map(|axis| {
            let [low, high] = bounds(traces, axis);
            high - low
        });
        u * v
    };
    let Some(outer) = (0..loops.len()).max_by(|a, b| size(&loops[*a]).total_cmp(&size(&loops[*b])))
    else {
        return;
    };
    for (axis, domain) in domains(surface).into_iter().enumerate() {
        let Some([start, period]) = domain else {
            continue;
        };
        let [low, high] = bounds(&loops[outer], axis);
        let turns = ((low - start) / period + EPS_DOMAIN).floor();
        if !turns.is_finite() {
            continue;
        }
        shift(&mut loops[outer], axis, -turns * period);
        let center = f64::midpoint(low, high) - turns * period;
        for (at, traces) in loops.iter_mut().enumerate() {
            let [low, high] = bounds(traces, axis);
            let turns = ((f64::midpoint(low, high) - center) / period).round();
            if at != outer && turns.is_finite() {
                shift(traces, axis, -turns * period);
            }
        }
    }
}

fn image(trace: BoundaryTrace, along: bool) -> Option<Image> {
    let deviation = trace.deviation;
    let (degree, mut points, mut knots) = if let Some(derived) = trace.derived {
        (DerivedPcurve::DEGREE, derived.control_points, derived.knots)
    } else {
        let mut places = if trace.params.is_empty() {
            vec![0.0, 1.0]
        } else {
            let (first, last) = (*trace.params.first()?, *trace.params.last()?);
            trace
                .params
                .iter()
                .map(|t| (t - first) / (last - first))
                .collect()
        };
        let mut points = trace.uv;
        if points.len() != places.len() || points.len() < 2 {
            return None;
        }
        let (from, to) = (points[0], points[points.len() - 1]);
        let straight = points.iter().zip(&places).all(|(uv, place)| {
            (0..2).all(|axis| {
                let on = (to[axis] - from[axis]).mul_add(*place, from[axis]);
                (uv[axis] - on).abs() <= EPS_LINE * (1.0 + on.abs())
            })
        });
        if straight {
            points = vec![from, to];
            places = vec![0.0, 1.0];
        }
        places.insert(0, 0.0);
        places.push(1.0);
        (1, points, places)
    };
    if !along {
        points.reverse();
        knots.reverse();
        for knot in &mut knots {
            *knot = 1.0 - *knot;
        }
    }
    let finite = points.iter().flatten().chain(&knots).all(|x| x.is_finite());
    let ordered = knots.windows(2).all(|pair| pair[0] <= pair[1]);
    (finite && ordered && deviation.is_finite()).then_some(Image {
        degree,
        points,
        knots,
        deviation,
    })
}
