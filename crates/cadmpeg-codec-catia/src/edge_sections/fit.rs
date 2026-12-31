// SPDX-License-Identifier: Apache-2.0
//! A cubic curve through points of the section of two surfaces.
//!
//! The curve has unit speed at its nodes. A span is split at the section point
//! nearest to its middle until the section points nearest to its quarters
//! are within the target distance.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::decode::{curve_point, curve_tangent, pcurve_uv};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::eval::normal_pair::NormalPair;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::trace::{
    parameter_rate, spline, trace, TraceLimits, TraceNode, TraceSpan,
};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::periods::lifted;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint2;

use crate::support::{Foot, Support};

pub(super) const FIT_TARGET_MM: f64 = 5.0e-5;
const SPLIT_DEPTH: u32 = 7;
const ADDED_NODES: usize = 256;
const SECTION_STEPS: usize = 16;
const SECTION_SETTLED_MM: f64 = 1.0e-7;
const CONTACT_SETTLED_MM: f64 = 1.0e-5;
pub(super) const CONTACT_SINE: f64 = 2.0e-2;
const LARGEST_TURN: f64 = 2.5;
const LARGEST_STRAY: f64 = 1.0e-3;
const CORNER_STEPS: u32 = 10;

#[derive(Clone)]
pub(super) struct SectionPoint {
    pub(super) point: Point3,
    pub(super) feet: Vec<Foot>,
    pub(super) contact: bool,
}

fn add_vec(a: Vector3, b: Vector3) -> Vector3 {
    Vector3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

fn sub_vec(a: Vector3, b: Vector3) -> Vector3 {
    Vector3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

impl SectionPoint {
    pub(super) fn starts(&self) -> Vec<Option<Foot>> {
        self.feet.iter().copied().map(Some).collect()
    }

    fn tangent(&self, heading: Vector3) -> Option<Vector3> {
        let direction = match self.feet.as_slice() {
            [first, second] if !self.contact => {
                let across = first.normal.cross(second.normal).unit()?;
                if across.dot(heading) < 0.0 {
                    across.scale(-1.0)
                } else {
                    across
                }
            }
            [first, ..] => sub_vec(heading, first.normal.scale(heading.dot(first.normal))),
            [] => heading,
        };
        direction.unit()
    }
}

pub(super) struct Sides<'a, 'ctx, 'index, 'ir> {
    pub(super) ctx: &'a DecodeContext<'ctx>,
    pub(super) supports: Vec<&'a Support<'index, 'ir>>,
}

impl Sides<'_, '_, '_, '_> {
    pub(super) fn section_point(
        &self,
        seed: Point3,
        near: Vec<Option<Foot>>,
        reach: f64,
    ) -> Result<Option<SectionPoint>, ResourceLimit> {
        let mut starts = near;
        starts.resize(self.supports.len(), None);
        let mut point = seed;
        let mut last = None;
        for _ in 0..SECTION_STEPS {
            let mut feet = Vec::new();
            for (support, near) in self.supports.iter().zip(&mut starts) {
                let Some(foot) = support.foot(self.ctx, point, *near)? else {
                    return Ok(None);
                };
                *near = Some(foot);
                feet.push(foot);
            }
            let (step, contact) = match feet.as_slice() {
                [only] => (only.point.vector_from(point), true),
                [first, second] => section_step(point, first, second),
                _ => return Ok(None),
            };
            point = point.translated(step, 1.0);
            if point.distance(seed) > reach {
                return Ok(None);
            }
            let settled = if contact {
                CONTACT_SETTLED_MM
            } else {
                SECTION_SETTLED_MM
            };
            last = Some(SectionPoint {
                point,
                feet,
                contact,
            });
            if step.norm() <= settled {
                return Ok(last);
            }
        }
        Ok(last.filter(|at| at.contact))
    }

    pub(super) fn distance(
        &self,
        point: Point3,
        near: &mut Vec<Option<Foot>>,
    ) -> Result<Option<f64>, ResourceLimit> {
        near.resize(self.supports.len(), None);
        let mut farthest = 0.0_f64;
        for (support, near) in self.supports.iter().zip(near) {
            let Some(foot) = support.foot(self.ctx, point, *near)? else {
                return Ok(None);
            };
            *near = Some(foot);
            farthest = farthest.max(foot.point.distance(point));
        }
        Ok(Some(farthest))
    }
}

fn section_step(point: Point3, first: &Foot, second: &Foot) -> (Vector3, bool) {
    let to_first = first.point.vector_from(point);
    let to_second = second.point.vector_from(point);
    let along = [to_first.dot(first.normal), to_second.dot(second.normal)];
    NormalPair::new([first.normal, second.normal])
        .least_step(along, CONTACT_SINE * CONTACT_SINE)
        .map_or_else(
            || (add_vec(to_first, to_second).scale(0.5), true),
            |step| (step, false),
        )
}

#[derive(Clone)]
struct Node {
    at: SectionPoint,
    point: Point3,
    tangent: Vector3,
}

struct Span {
    from: Node,
    to: Node,
    length: f64,
}

impl Span {
    fn new(from: Node, to: Node) -> Self {
        let chord = from.point.distance(to.point);
        let half = 0.5
            * from
                .tangent
                .dot(to.tangent)
                .clamp(-1.0, 1.0)
                .acos()
                .min(LARGEST_TURN);
        let length = if half > f64::EPSILON.sqrt() {
            chord * half / half.sin()
        } else {
            chord
        };
        Self { from, to, length }
    }

    fn poles(&self) -> [Point3; 4] {
        let third = self.length / 3.0;
        [
            self.from.point,
            self.from.point.translated(self.from.tangent, third),
            self.to.point.translated(self.to.tangent, -third),
            self.to.point,
        ]
    }

    fn point(&self, fraction: f64) -> Point3 {
        let poles = self.poles().map(<[f64; 3]>::from);
        let weights = cubic_weights(fraction);
        let [x, y, z] = [0, 1, 2].map(|axis| {
            poles
                .iter()
                .zip(weights)
                .map(|(pole, weight)| pole[axis] * weight)
                .sum::<f64>()
        });
        Point3::new(x, y, z)
    }

    fn heading(&self, fraction: f64) -> Vector3 {
        let [a, b, c, d] = self.poles();
        let rest = 1.0 - fraction;
        add_vec(
            add_vec(
                b.vector_from(a).scale(rest * rest),
                c.vector_from(b).scale(2.0 * rest * fraction),
            ),
            d.vector_from(c).scale(fraction * fraction),
        )
    }
}

fn cubic_weights(fraction: f64) -> [f64; 4] {
    let rest = 1.0 - fraction;
    [
        rest * rest * rest,
        3.0 * rest * rest * fraction,
        3.0 * rest * fraction * fraction,
        fraction * fraction * fraction,
    ]
}

pub(super) struct Fit {
    pub(super) curve: NurbsCurve,
    pub(super) range: [f64; 2],
    pub(super) distance: f64,
    pub(super) knots: Vec<f64>,
}

pub(super) fn fit(
    sides: &Sides<'_, '_, '_, '_>,
    track: &[SectionPoint],
    ends: [Point3; 2],
    reach: f64,
    largest: f64,
) -> Result<Option<Fit>, ResourceLimit> {
    let Some(nodes) = nodes(track, ends) else {
        return Ok(None);
    };
    let mut distance = nodes
        .iter()
        .map(|node| node.point.distance(node.at.point))
        .fold(0.0, f64::max);
    let mut open = nodes
        .windows(2)
        .rev()
        .map(|pair| (Span::new(pair[0].clone(), pair[1].clone()), 0_u32))
        .collect::<Vec<_>>();
    let mut spans = Vec::new();
    let mut added = 0_usize;
    while let Some((span, depth)) = open.pop() {
        let mut miss = 0.0_f64;
        let mut gap = 0.0_f64;
        let mut middle = None;
        for fraction in [0.5, 0.25, 0.75] {
            let near = if fraction > 0.5 { &span.to } else { &span.from };
            let point = span.point(fraction);
            let Some(at) = sides.section_point(point, near.at.starts(), reach)? else {
                return Ok(None);
            };
            miss = miss.max(at.point.distance(point));
            for foot in &at.feet {
                gap = gap.max(foot.point.distance(point));
            }
            if middle.is_none() {
                middle = Some(at);
            }
            if miss > FIT_TARGET_MM {
                break;
            }
        }
        let split = middle
            .filter(|_| miss > FIT_TARGET_MM && depth < SPLIT_DEPTH && added < ADDED_NODES)
            .and_then(|at| {
                let tangent = at.tangent(span.heading(0.5))?;
                Some(Node {
                    point: at.point,
                    at,
                    tangent,
                })
            });
        if let Some(node) = split {
            let Some(next_added) = added.checked_add(1) else {
                return Ok(None);
            };
            let Some(next_depth) = depth.checked_add(1) else {
                return Ok(None);
            };
            added = next_added;
            open.push((Span::new(node.clone(), span.to), next_depth));
            open.push((Span::new(span.from, node), next_depth));
        } else {
            distance = distance.max(miss).max(gap);
            if distance > largest {
                return Ok(None);
            }
            spans.push(span);
        }
    }
    let mut knots = vec![0.0];
    for span in &spans {
        let last = knots.last().copied().unwrap_or_default();
        knots.push(last + span.length);
    }
    if knots.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Ok(None);
    }
    let mut poles = Vec::new();
    for span in &spans {
        let [first, second, third, _] = span.poles();
        if poles.is_empty() {
            poles.push(first);
        }
        poles.extend([second, third]);
    }
    poles.extend(spans.last().map(|span| span.to.point));
    let range = [0.0, knots.last().copied().unwrap_or_default()];
    Ok(NurbsCurve::from_lanes(
        3,
        crate::nurbs::clamped_uniform_knots(&knots, 4, 2),
        poles,
        None,
        false,
    )
    .ok()
    .map(|curve| Fit {
        curve,
        range,
        distance,
        knots,
    }))
}

fn nodes(track: &[SectionPoint], ends: [Point3; 2]) -> Option<Vec<Node>> {
    let last = track.len().checked_sub(1).filter(|last| *last > 0)?;
    let points = track
        .iter()
        .enumerate()
        .map(|(index, at)| match index {
            0 => ends[0],
            index if index == last => ends[1],
            _ => at.point,
        })
        .collect::<Vec<_>>();
    let chords = points
        .windows(2)
        .map(|pair| {
            let chord = pair[1].vector_from(pair[0]);
            let length = chord.norm();
            (length > 0.0).then(|| (chord.scale(1.0 / length), length))
        })
        .collect::<Option<Vec<_>>>()?;
    let inner = |index: usize| {
        let (before, before_length) = *chords.get(index.checked_sub(1)?)?;
        let (after, after_length) = *chords.get(index)?;
        Some(add_vec(
            before.scale(after_length),
            after.scale(before_length),
        ))
    };
    track
        .iter()
        .zip(&points)
        .enumerate()
        .map(|(index, (at, &point))| {
            let heading = if last == 1 {
                chords.first()?.0
            } else if index == 0 {
                mirrored(chords.first()?.0, inner(1)?)?
            } else if index == last {
                let prev = last.checked_sub(1)?;
                mirrored(chords.get(prev)?.0, inner(prev)?)?
            } else {
                inner(index)?
            };
            Some(Node {
                at: at.clone(),
                point,
                tangent: at.tangent(heading)?,
            })
        })
        .collect()
}

fn mirrored(chord: Vector3, tangent: Vector3) -> Option<Vector3> {
    let tangent = tangent.unit()?;
    let mirrored = sub_vec(chord.scale(2.0 * chord.dot(tangent)), tangent);
    Some(if mirrored.dot(chord) > 0.0 {
        mirrored
    } else {
        chord
    })
}

/// The image of `curve` on the support `side`, from the stations `parameters`
/// and inside of the parameter ranges of the support, and its largest measured distance from the curve.
pub(super) fn parameter_curve(
    sides: &Sides<'_, '_, '_, '_>,
    side: usize,
    curve: &SolvedCurveGeometry,
    parameters: &[f64],
) -> Result<Option<(PcurveGeometry, f64)>, ResourceLimit> {
    let ctx = sides.ctx;
    let support = sides.supports[side];
    let periods = support.periods();
    let at = |t: f64| finite_or_refusal(curve_point(ctx, curve, t));
    let station = |t: f64, near: Option<Foot>, beside: Option<Point2>| {
        let Some(point) = at(t)? else {
            return Ok(None);
        };
        let Some(foot) = support.foot_beside(ctx, point.get(), near)? else {
            return Ok(None);
        };
        let uv = beside.map_or(foot.uv, |beside| lifted(foot.uv, beside, periods));
        let (uv, _) = support.held(uv);
        let node = TraceNode {
            tangent: finite_or_refusal(curve_tangent(ctx, curve, t))?
                .and_then(|along| parameter_rate(foot.partials, along.get())),
            ..TraceNode::new(t, uv)
        };
        Ok::<_, ResourceLimit>(Some((node, foot, foot.point.distance(point.get()))))
    };
    let miss = |uv: Point2, t: f64| {
        Ok::<_, ResourceLimit>(match (support.point(ctx, uv)?, at(t)?) {
            (Some(image), Some(point)) => image.distance(point.get()),
            _ => f64::INFINITY,
        })
    };
    let gap = |span: &TraceSpan, fraction: f64| {
        let (uv, moved) = support.held(span.point(fraction));
        if moved > LARGEST_STRAY {
            return Ok(f64::INFINITY);
        }
        miss(uv, span.parameter(fraction))
    };
    // An end can lie at a point without a foot, so the walk starts between them.
    let (before, inside, after) = match parameters {
        [low, high] => (&parameters[..1], 0.5 * (low + high), &parameters[1..]),
        _ => {
            let (before, rest) = parameters.split_at(parameters.len() / 2);
            let Some((&inside, after)) = rest.split_first() else {
                return Ok(None);
            };
            (before, inside, after)
        }
    };
    let Some((middle, foot, _)) = station(inside, None, None)? else {
        return Ok(None);
    };
    // Where a carrier shrinks to a point, no foot gives the parameters. They
    // are the limit along the edge, and such a point is an end of the edge.
    let corner = |end: f64, (beside, foot): (TraceNode, Foot)| {
        let (mut last, mut near) = (beside, foot);
        for _ in 0..CORNER_STEPS {
            match station(0.5 * (last.t + end), Some(near), Some(last.uv))? {
                Some((node, foot, _)) if node.tangent.is_some() => (last, near) = (node, foot),
                _ => break,
            }
        }
        Ok::<_, ResourceLimit>(last.tangent.map(|rate| {
            let rest = end - last.t;
            let uv = Point2::new(last.uv.u + rest * rate.u, last.uv.v + rest * rate.v);
            TraceNode {
                tangent: Some(rate),
                ..TraceNode::new(end, support.held(uv).0)
            }
        }))
    };
    let walk = |parameters: &mut dyn Iterator<Item = &f64>| {
        let mut parameters = parameters.peekable();
        let mut nodes = Vec::new();
        let mut last = (middle, foot);
        while let Some(&t) = parameters.next() {
            let node = match station(t, Some(last.1), Some(last.0.uv))? {
                Some((node, foot, _)) => {
                    last = (node, foot);
                    Some(node)
                }
                None if parameters.peek().is_none() => corner(t, last)?,
                None => None,
            };
            let Some(node) = node else {
                return Ok::<_, ResourceLimit>(None);
            };
            nodes.push(node);
        }
        Ok(Some(nodes))
    };
    let (Some(mut nodes), Some(after)) =
        (walk(&mut before.iter().rev())?, walk(&mut after.iter())?)
    else {
        return Ok(None);
    };
    nodes.reverse();
    nodes.push(middle);
    nodes.extend(after);
    let Some(node_limit) = nodes.len().checked_add(ADDED_NODES) else {
        return Ok(None);
    };
    let limits = TraceLimits {
        gap: FIT_TARGET_MM,
        depth: SPLIT_DEPTH,
        nodes: node_limit,
    };
    let traced = trace(&nodes, limits, gap, |span| {
        let beside = span.point(0.5);
        let near = support.foot_at(ctx, beside)?;
        let middle = station(span.parameter(0.5), near, Some(beside))?;
        Ok::<_, ResourceLimit>(middle.map(|(node, _, off)| (node, off)))
    })?;
    let Some(mut nurbs) = spline(&traced.nodes) else {
        return Ok(None);
    };
    let held = nurbs.try_map_control_points_in_place(|pole| {
        FinitePoint2::new(support.held(pole.get()).0).ok_or(())
    });
    if held.is_err() {
        return Ok(None);
    }
    let image = PcurveGeometry::Nurbs { nurbs };
    let off = |t: f64| match finite_or_refusal(pcurve_uv(ctx, &image, t))? {
        Some(uv) => miss(uv.get(), t),
        None => Ok(f64::INFINITY),
    };
    let mut distance = 0.0_f64;
    for node in &traced.nodes {
        distance = distance.max(off(node.t)?);
    }
    for pair in traced.nodes.windows(2) {
        let span = TraceSpan::between(&pair[0], &pair[1]);
        for fraction in [0.25, 0.5, 0.75] {
            distance = distance.max(off(span.parameter(fraction))?);
        }
    }
    Ok(Some((image, distance)))
}
