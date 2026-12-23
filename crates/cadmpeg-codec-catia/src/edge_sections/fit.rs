// SPDX-License-Identifier: Apache-2.0
//! A cubic curve through points of the section of two surfaces.
//!
//! The curve has unit speed at its nodes. A span is split at the section point
//! nearest to its middle until the section points nearest to its quarters
//! are within the target distance.

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use super::support::{tangent_components, Foot, Support};

/// The distance, in millimetres, between a fitted curve and the section at
/// which a span is not split.
pub(super) const FIT_TARGET_MM: f64 = 5.0e-5;
/// Splits of one span between two display points.
const SPLIT_DEPTH: usize = 7;
/// Nodes of one fitted curve beyond its display points.
const ADDED_NODES: usize = 256;
/// Newton steps onto the section.
const SECTION_STEPS: usize = 16;
/// Largest move, in millimetres, of a settled section point.
const SECTION_SETTLED_MM: f64 = 1.0e-7;
/// Largest move, in millimetres, of a settled point between surfaces that
/// touch, which do not fix it across their contact curve.
const CONTACT_SETTLED_MM: f64 = 1.0e-5;
/// Sine of the angle between two surfaces below which they touch.
const CONTACT_SINE: f64 = 2.0e-2;
/// Turn between two nodes beyond which the arc length estimate stops.
const LARGEST_TURN: f64 = 2.5;

/// A point of the section with the foot on each side.
#[derive(Clone)]
pub(super) struct SectionPoint {
    pub(super) point: Point3,
    pub(super) feet: Vec<Foot>,
    /// Whether the surfaces touch here, so that they do not fix the point
    /// across the section.
    pub(super) contact: bool,
}

impl SectionPoint {
    /// The feet from which the feet of a near point are searched.
    pub(super) fn starts(&self) -> Vec<Option<Foot>> {
        self.feet.iter().copied().map(Some).collect()
    }

    /// The unit tangent of the section, along `heading`.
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
            [first, ..] => heading - first.normal.scale(heading.dot(first.normal)),
            [] => heading,
        };
        direction.unit()
    }
}

/// The surfaces beside an edge.
pub(super) struct Sides<'a, 'ctx, 'index, 'ir> {
    pub(super) ctx: &'a DecodeContext<'ctx>,
    pub(super) supports: Vec<&'a Support<'index, 'ir>>,
}

impl Sides<'_, '_, '_, '_> {
    /// The point on every side nearest to `seed`.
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
        // The gap of two surfaces that touch still moves the point along them.
        Ok(last.filter(|at| at.contact))
    }

    /// The distance from `point` to the farthest side.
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

/// The least step onto the tangent planes of both feet. Where the surfaces
/// touch, it goes to the middle of their gap.
fn section_step(point: Point3, first: &Foot, second: &Foot) -> (Vector3, bool) {
    let to_first = first.point.vector_from(point);
    let to_second = second.point.vector_from(point);
    let sine = first.normal.cross(second.normal).norm();
    if sine < CONTACT_SINE {
        return ((to_first + to_second).scale(0.5), true);
    }
    let cosine = first.normal.dot(second.normal);
    let along = [to_first.dot(first.normal), to_second.dot(second.normal)];
    let squared = sine * sine;
    let step = first.normal.scale((along[0] - cosine * along[1]) / squared)
        + second
            .normal
            .scale((along[1] - cosine * along[0]) / squared);
    (step, false)
}

#[derive(Clone)]
struct Node {
    at: SectionPoint,
    /// The curve passes here, which is a vertex at the ends.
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
        b.vector_from(a).scale(rest * rest)
            + c.vector_from(b).scale(2.0 * rest * fraction)
            + d.vector_from(c).scale(fraction * fraction)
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

/// A fitted section curve.
pub(super) struct Fit {
    pub(super) curve: NurbsCurve,
    pub(super) range: [f64; 2],
    /// The largest measured distance to the section and to each side.
    pub(super) distance: f64,
    spans: Vec<Span>,
    knots: Vec<f64>,
}

/// Fit the section through `track`, which starts and ends at `ends`. There is
/// no fit when its distance exceeds `largest`.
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
        .map(|pair| (Span::new(pair[0].clone(), pair[1].clone()), 0))
        .collect::<Vec<_>>();
    let mut spans = Vec::new();
    let mut added = 0;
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
            added += 1;
            open.push((Span::new(node.clone(), span.to), depth + 1));
            open.push((Span::new(span.from, node), depth + 1));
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
    Ok(
        NurbsCurve::from_lanes(3, doubled(&knots), poles, None, false)
            .ok()
            .map(|curve| Fit {
                curve,
                range,
                distance,
                spans,
                knots,
            }),
    )
}

/// The knot vector of a cubic with a continuous tangent.
fn doubled(knots: &[f64]) -> Vec<f64> {
    let mut all = Vec::new();
    for (index, &knot) in knots.iter().enumerate() {
        let end = index == 0 || index + 1 == knots.len();
        all.extend(std::iter::repeat_n(knot, if end { 4 } else { 2 }));
    }
    all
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
        let (before, before_length) = chords[index - 1];
        let (after, after_length) = chords[index];
        before.scale(after_length) + after.scale(before_length)
    };
    track
        .iter()
        .zip(&points)
        .enumerate()
        .map(|(index, (at, &point))| {
            let heading = if last == 1 {
                chords[0].0
            } else if index == 0 {
                mirrored(chords[0].0, inner(1))?
            } else if index == last {
                mirrored(chords[last - 1].0, inner(last - 1))?
            } else {
                inner(index)
            };
            Some(Node {
                at: at.clone(),
                point,
                tangent: at.tangent(heading)?,
            })
        })
        .collect()
}

/// The end tangent of the arc over `chord` whose other tangent is `tangent`.
fn mirrored(chord: Vector3, tangent: Vector3) -> Option<Vector3> {
    let tangent = tangent.unit()?;
    let mirrored = chord.scale(2.0 * chord.dot(tangent)) - tangent;
    Some(if mirrored.dot(chord) > 0.0 {
        mirrored
    } else {
        chord
    })
}

/// The parameter curve of `fit` on side `side`, with the largest measured
/// distance between its image and the fitted curve.
pub(super) fn parameter_curve(
    sides: &Sides<'_, '_, '_, '_>,
    fit: &Fit,
    side: usize,
) -> Result<Option<(PcurveNurbs, f64)>, ResourceLimit> {
    let support = sides.supports[side];
    let periods = support.periods();
    let mut poles = Vec::<Point2>::new();
    let mut distance = 0.0_f64;
    for span in &fit.spans {
        let start = poles.last().copied().unwrap_or(span.from.at.feet[side].uv);
        let end = unwrapped(span.to.at.feet[side].uv, start, periods);
        let mut inner = [start, end];
        for ((node, pole), third) in [&span.from, &span.to]
            .into_iter()
            .zip(&mut inner)
            .zip([span.length / 3.0, -span.length / 3.0])
        {
            let Some([du, dv]) = tangent_components(node.at.feet[side].partials, node.tangent)
            else {
                return Ok(None);
            };
            *pole = Point2::new(pole.u + third * du, pole.v + third * dv);
        }
        if poles.is_empty() {
            poles.push(start);
        }
        let row = [start, inner[0], inner[1], end];
        poles.extend(&row[1..]);
        for fraction in [0.25, 0.5, 0.75] {
            let weights = cubic_weights(fraction);
            let at = |lane: fn(Point2) -> f64| {
                row.iter()
                    .zip(weights)
                    .map(|(pole, weight)| lane(*pole) * weight)
                    .sum::<f64>()
            };
            let uv = Point2::new(at(|pole| pole.u), at(|pole| pole.v));
            let Some(image) = support.point(sides.ctx, uv)? else {
                return Ok(None);
            };
            distance = distance.max(image.distance(span.point(fraction)));
        }
    }
    let mut knots = Vec::new();
    for (index, &knot) in fit.knots.iter().enumerate() {
        let end = index == 0 || index + 1 == fit.knots.len();
        knots.extend(std::iter::repeat_n(knot, if end { 4 } else { 3 }));
    }
    Ok(PcurveNurbs::from_lanes(3, knots, poles, None, false)
        .ok()
        .map(|curve| (curve, distance)))
}

/// `value` moved by whole periods to the sheet of `near`.
fn unwrapped(value: Point2, near: Point2, periods: [Option<f64>; 2]) -> Point2 {
    let lane = |value: f64, near: f64, period: Option<f64>| match period {
        Some(period) => value + ((near - value) / period).round() * period,
        None => value,
    };
    Point2::new(
        lane(value.u, near.u, periods[0]),
        lane(value.v, near.v, periods[1]),
    )
}
