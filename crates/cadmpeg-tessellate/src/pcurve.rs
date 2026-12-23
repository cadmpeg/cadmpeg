// SPDX-License-Identifier: Apache-2.0
//! Derived pcurves: chains of cubic Hermite spans in the parameter plane of
//! a face, each span mapped onto the surface within a stated distance of the
//! edge curve.

use cadmpeg_ir::eval::{curve_tangent_solved, finite_or_refusal};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::index::StandardIndex;
use cadmpeg_ir::math::Vector3;

use crate::boundary::{Sampler, Traced};
use crate::face::Refusal;
use crate::plane::{distance, dot, midpoint, Uv};
use crate::surface::Carrier;

/// Deepest bisection of one derived pcurve span.
const PCURVE_DEPTH: u32 = 24;
/// Largest node count of one derived pcurve.
// resource-cap: MAX_PCURVE_SAMPLES = N
const MAX_PCURVE_SAMPLES: usize = 1 << 16;
/// Ratio of the determinant of the surface metric to the product of its
/// diagonal terms below which the parameter tangent of a curve on the
/// surface has no stable value, as near a pole.
const METRIC_CONDITION: f64 = 1e-10;
/// Share of a coedge's parameter span that one finite-difference step of
/// the edge curve takes.
const DIFFERENCE_STEP: f64 = 1.0 / 1_048_576.0;
/// Span parameters, other than the middle, at which a span is checked
/// against the edge curve once its middle lies within the tolerance.
const QUARTERS: [f64; 2] = [0.25, 0.75];

/// A derived pcurve: a clamped cubic B-spline in the parameters of a face.
/// Its parameter runs from zero to one in proportion to the edge-curve
/// parameter, and each span between knots is a cubic Hermite interpolant of
/// the projected edge curve, or a straight span where the surface metric is
/// singular.
#[derive(Debug, Clone, PartialEq)]
pub struct DerivedPcurve {
    /// Control points in the parameters of the face.
    pub control_points: Vec<[f64; 2]>,
    /// Clamped knots: four at each end, two at each interior knot across
    /// which the curve is tangent-continuous, three at the others.
    pub knots: Vec<f64>,
}

impl DerivedPcurve {
    /// The degree of every derived pcurve.
    pub const DEGREE: usize = 3;
}

/// One node of a derived pcurve: an edge-curve parameter, the parameters
/// of the surface point nearest its curve point, and the parameter tangent
/// of the curve there.
#[derive(Debug, Clone, Copy)]
struct Node {
    t: f64,
    uv: Uv,
    /// `d(uv)/dt`; `None` where the surface metric or the curve tangent has
    /// no value.
    tangent: Option<Uv>,
}

/// The cubic Bézier control points of the span from `a` to `b`: the Hermite
/// interpolant of their parameters and tangents, or the straight span
/// between them when either tangent has no value.
fn controls(a: &Node, b: &Node) -> [Uv; 4] {
    let step = (b.t - a.t) / 3.0;
    match (a.tangent, b.tangent) {
        (Some(start), Some(end)) => [
            a.uv,
            [a.uv[0] + step * start[0], a.uv[1] + step * start[1]],
            [b.uv[0] - step * end[0], b.uv[1] - step * end[1]],
            b.uv,
        ],
        _ => [
            a.uv,
            [
                a.uv[0] + (b.uv[0] - a.uv[0]) / 3.0,
                a.uv[1] + (b.uv[1] - a.uv[1]) / 3.0,
            ],
            [
                b.uv[0] - (b.uv[0] - a.uv[0]) / 3.0,
                b.uv[1] - (b.uv[1] - a.uv[1]) / 3.0,
            ],
            b.uv,
        ],
    }
}

/// The point at `s` in `[0, 1]` of the cubic Bézier span `p`.
fn bezier(p: &[Uv; 4], s: f64) -> Uv {
    let r = 1.0 - s;
    let weights = [r * r * r, 3.0 * r * r * s, 3.0 * r * s * s, s * s * s];
    let mut out = [0.0; 2];
    for axis in 0..2 {
        out[axis] = weights[0] * p[0][axis]
            + weights[1] * p[1][axis]
            + weights[2] * p[2][axis]
            + weights[3] * p[3][axis];
    }
    out
}

/// A derived pcurve of `traced` whose spans mapped onto the surface lie
/// within `tolerance` of the edge curve at their middles and quarters, or
/// within that tolerance plus the distance from the edge curve to the
/// surface there. Returns `None` where the chords of `traced` already lie
/// within `tolerance` at their middles, where the edge has no curve, or
/// where the pcurve takes more than [`MAX_PCURVE_SAMPLES`] nodes; otherwise
/// also the largest distance from a node added between the samples of
/// `traced` to the surface.
pub(crate) fn derive(
    sampler: &Sampler<'_, '_>,
    carrier: &Carrier<'_, '_>,
    traced: &Traced<'_>,
    tolerance: f64,
) -> Result<Option<(DerivedPcurve, f64)>, Refusal> {
    let Some(curve) = sampler
        .index
        .edges(traced.coedge.edge.as_str(), StandardIndex)
        .and_then(cadmpeg_ir::topology::Edge::curve)
    else {
        return Ok(None);
    };
    let (Some(&first), Some(&last)) = (traced.params.first(), traced.params.last()) else {
        return Ok(None);
    };
    let solved = sampler
        .index
        .procedural_curves_for_curve(curve.as_str(), StandardIndex)
        .is_none_or(<[_]>::is_empty)
        .then(|| {
            sampler
                .index
                .curves(curve.as_str(), StandardIndex)
                .and_then(|curve| curve.geometry.solved())
        })
        .flatten();
    let derivation = Derivation {
        sampler,
        carrier,
        curve,
        solved,
        range: [first.min(last), first.max(last)],
        tolerance,
    };
    if derivation.chords_follow(traced)? {
        return Ok(None);
    }
    let mut nodes = Vec::with_capacity(traced.uv.len());
    for (t, uv) in traced.params.iter().zip(&traced.uv) {
        nodes.push(Node {
            t: *t,
            uv: *uv,
            tangent: derivation.tangent(*t, *uv)?,
        });
    }
    let mut out = Derived {
        nodes: vec![nodes[0]],
        off: 0.0,
    };
    for pair in nodes.windows(2) {
        derivation.bisect(&pair[0], &pair[1], 0, &mut out)?;
        if out.nodes.len() > MAX_PCURVE_SAMPLES {
            return Ok(None);
        }
    }
    Ok(spline(&out.nodes).map(|spline| (spline, out.off)))
}

/// The nodes of a derived pcurve, and the largest distance from an added
/// node to the surface.
struct Derived {
    nodes: Vec<Node>,
    off: f64,
}

/// The fixed inputs of one derived pcurve.
struct Derivation<'s, 'a, 'b, 'c, 'd> {
    sampler: &'s Sampler<'a, 'b>,
    carrier: &'s Carrier<'c, 'd>,
    curve: &'s CurveId,
    /// The stored geometry the curve's points come from, when they come
    /// from no procedural definition.
    solved: Option<&'s SolvedCurveGeometry>,
    /// The edge-curve parameters the coedge spans.
    range: [f64; 2],
    tolerance: f64,
}

impl Derivation<'_, '_, '_, '_, '_> {
    /// Whether the chord between each two consecutive samples of `traced`,
    /// mapped onto the surface at its middle, lies within the tolerance of
    /// the edge curve there.
    fn chords_follow(&self, traced: &Traced<'_>) -> Result<bool, Refusal> {
        for (params, uv) in traced.params.windows(2).zip(traced.uv.windows(2)) {
            let Some(on_curve) = self
                .sampler
                .curve_point(self.curve, f64::midpoint(params[0], params[1]))?
            else {
                continue;
            };
            let Some(on_chord) = self.carrier.point_uncached(midpoint(uv[0], uv[1]))? else {
                continue;
            };
            if distance(on_curve, on_chord) > self.tolerance {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The first derivative of the edge curve at `t`: exact for stored
    /// geometry, a second-order finite difference inside the coedge's
    /// range otherwise.
    fn curve_tangent(&self, t: f64) -> Result<Option<Vector3>, Refusal> {
        if let Some(geometry) = self.solved {
            let sampler = self.sampler;
            return finite_or_refusal(
                sampler
                    .admission
                    .within_work_slice(sampler.work, |admission| {
                        curve_tangent_solved(admission, geometry, t)
                    }),
            )
            .map(|tangent| tangent.map(cadmpeg_ir::units::FiniteVector3::get))
            .map_err(|limit| {
                Refusal::new(format!(
                    "an evaluation exceeded a resource limit: {limit:?}"
                ))
            });
        }
        let [low, high] = self.range;
        let step = (high - low) * DIFFERENCE_STEP;
        if !(step.is_finite() && step > 0.0) {
            return Ok(None);
        }
        let at = |t: f64| self.sampler.curve_point(self.curve, t);
        let (taps, weights): ([f64; 3], [f64; 3]) = if t - step >= low && t + step <= high {
            ([t - step, t, t + step], [-0.5, 0.0, 0.5])
        } else if t + 2.0 * step <= high {
            ([t, t + step, t + 2.0 * step], [-1.5, 2.0, -0.5])
        } else {
            ([t - 2.0 * step, t - step, t], [0.5, -2.0, 1.5])
        };
        let mut sum = Vector3::new(0.0, 0.0, 0.0);
        for (tap, weight) in taps.into_iter().zip(weights) {
            if weight == 0.0 {
                continue;
            }
            let Some(point) = at(tap)? else {
                return Ok(None);
            };
            let factor = weight / step;
            sum = Vector3::new(
                sum.x + point.x * factor,
                sum.y + point.y * factor,
                sum.z + point.z * factor,
            );
        }
        Ok(Some(sum))
    }

    /// `d(uv)/dt` of the edge curve on the surface at `t`, where the curve
    /// point projects to `uv`: the least-squares solution of
    /// `[S_u S_v] · d(uv)/dt = C'(t)`.
    fn tangent(&self, t: f64, uv: Uv) -> Result<Option<Uv>, Refusal> {
        let Some(partials) = self.carrier.partials(uv)? else {
            return Ok(None);
        };
        let (a, b, c) = (
            dot(partials.du, partials.du),
            dot(partials.du, partials.dv),
            dot(partials.dv, partials.dv),
        );
        let determinant = a * c - b * b;
        if !(determinant.is_finite() && determinant > METRIC_CONDITION * a * c) {
            return Ok(None);
        }
        let Some(along) = self.curve_tangent(t)? else {
            return Ok(None);
        };
        let (r1, r2) = (dot(partials.du, along), dot(partials.dv, along));
        let tangent = [
            (c * r1 - b * r2) / determinant,
            (a * r2 - b * r1) / determinant,
        ];
        Ok(tangent
            .iter()
            .all(|value| value.is_finite())
            .then_some(tangent))
    }

    /// The distance between the edge curve and the span `span` from edge
    /// parameter `from` to `to`, mapped onto the surface, at span parameter
    /// `at`; zero where either has no point.
    fn gap(&self, span: &[Uv; 4], from: f64, to: f64, at: f64) -> Result<f64, Refusal> {
        let t = from + (to - from) * at;
        let Some(on_curve) = self.sampler.curve_point(self.curve, t)? else {
            return Ok(0.0);
        };
        Ok(self
            .carrier
            .point_uncached(bezier(span, at))?
            .map_or(0.0, |on_span| distance(on_curve, on_span)))
    }

    fn bisect(&self, a: &Node, b: &Node, depth: u32, out: &mut Derived) -> Result<(), Refusal> {
        // The caller refuses a pcurve with more nodes than the cap.
        if out.nodes.len() > MAX_PCURVE_SAMPLES {
            return Ok(());
        }
        let p = controls(a, b);
        let middle = f64::midpoint(a.t, b.t);
        let seed = bezier(&p, 0.5);
        let Some(on_curve) = self.sampler.curve_point(self.curve, middle)? else {
            out.nodes.push(*b);
            return Ok(());
        };
        let Some(on_span) = self.carrier.point(seed)? else {
            out.nodes.push(*b);
            return Ok(());
        };
        let mut gap = distance(on_curve, on_span);
        if gap <= self.tolerance {
            for s in QUARTERS {
                gap = gap.max(self.gap(&p, a.t, b.t, s)?);
                if gap > self.tolerance {
                    break;
                }
            }
        }
        if gap <= self.tolerance || depth >= PCURVE_DEPTH {
            out.nodes.push(*b);
            return Ok(());
        }
        let projected = self.carrier.project(on_curve, seed)?.unwrap_or(seed);
        let projected = [
            self.carrier.nearest_branch(0, projected[0], seed[0]),
            self.carrier.nearest_branch(1, projected[1], seed[1]),
        ];
        // A curve that lies off the surface by itself cannot be followed more
        // closely than that distance.
        let off = self
            .carrier
            .point(projected)?
            .map_or(0.0, |on_surface| distance(on_curve, on_surface));
        out.off = out.off.max(off);
        if gap <= self.tolerance + off {
            out.nodes.push(*b);
            return Ok(());
        }
        let mid = Node {
            t: middle,
            uv: projected,
            tangent: self.tangent(middle, projected)?,
        };
        self.bisect(a, &mid, depth + 1, out)?;
        self.bisect(&mid, b, depth + 1, out)
    }
}

/// The clamped cubic B-spline through the Bézier spans between consecutive
/// `nodes`, with knots in proportion to their edge-curve parameters. An
/// interior node between two Hermite spans shares its tangent with both, so
/// the spline is tangent-continuous there and keeps a double knot.
fn spline(nodes: &[Node]) -> Option<DerivedPcurve> {
    let (first, last) = (nodes.first()?, nodes.last()?);
    let span = last.t - first.t;
    if nodes.len() < 2 || !(span.is_finite() && span != 0.0) {
        return None;
    }
    let mut control_points = vec![first.uv];
    let mut knots = vec![0.0; 4];
    let mut previous = 0.0;
    for (at, pair) in nodes.windows(2).enumerate() {
        let p = controls(&pair[0], &pair[1]);
        control_points.extend([p[1], p[2]]);
        let Some(next) = nodes.get(at + 2) else {
            control_points.push(p[3]);
            knots.extend([1.0; 4]);
            break;
        };
        let knot = (pair[1].t - first.t) / span;
        if !(knot > previous && knot < 1.0) {
            return None;
        }
        previous = knot;
        let smooth =
            pair[0].tangent.is_some() && pair[1].tangent.is_some() && next.tangent.is_some();
        if smooth {
            knots.extend([knot; 2]);
        } else {
            control_points.push(p[3]);
            knots.extend([knot; 3]);
        }
    }
    Some(DerivedPcurve {
        control_points,
        knots,
    })
}

#[cfg(test)]
mod tests;
