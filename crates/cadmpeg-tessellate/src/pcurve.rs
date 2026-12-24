// SPDX-License-Identifier: Apache-2.0
//! Derived pcurves: chains of cubic Hermite spans in the parameter plane of
//! a face, each span mapped onto the surface within a stated distance of the
//! edge curve.

use cadmpeg_ir::eval::{curve_tangent_solved, finite_or_refusal};
use cadmpeg_ir::geometry::pcurve::trace::{spline, trace, TraceLimits, TraceNode, TraceSpan};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::index::StandardIndex;
use cadmpeg_ir::math::{Point2, Vector3};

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
        nodes.push(derivation.node(*t, *uv)?);
    }
    let limits = TraceLimits {
        gap: tolerance,
        depth: PCURVE_DEPTH,
        nodes: MAX_PCURVE_SAMPLES,
    };
    let trace = trace(
        &nodes,
        limits,
        |span, at| derivation.gap(span, at),
        |span| derivation.middle(span),
    )?;
    if trace.nodes.len() >= MAX_PCURVE_SAMPLES {
        return Ok(None);
    }
    Ok(unit_spline(&trace.nodes).map(|spline| (spline, trace.off)))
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

    fn node(&self, t: f64, uv: Uv) -> Result<TraceNode, Refusal> {
        Ok(TraceNode {
            t,
            uv: Point2::new(uv[0], uv[1]),
            tangent: self
                .tangent(t, uv)?
                .map(|tangent| Point2::new(tangent[0], tangent[1])),
        })
    }

    /// The distance between the edge curve and `span`, mapped onto the
    /// surface, at `fraction` of it; zero where either has no point.
    fn gap(&self, span: &TraceSpan, fraction: f64) -> Result<f64, Refusal> {
        let t = span.parameter(fraction);
        let Some(on_curve) = self.sampler.curve_point(self.curve, t)? else {
            return Ok(0.0);
        };
        let uv = span.point(fraction);
        Ok(self
            .carrier
            .point_uncached([uv.u, uv.v])?
            .map_or(0.0, |on_span| distance(on_curve, on_span)))
    }

    /// The node at the middle of `span` and the distance from the edge curve
    /// to the surface there.
    fn middle(&self, span: &TraceSpan) -> Result<Option<(TraceNode, f64)>, Refusal> {
        let t = span.parameter(0.5);
        let Some(on_curve) = self.sampler.curve_point(self.curve, t)? else {
            return Ok(None);
        };
        let seed = span.point(0.5);
        let seed = [seed.u, seed.v];
        let projected = self.carrier.project(on_curve, seed)?.unwrap_or(seed);
        let projected = [
            self.carrier.nearest_branch(0, projected[0], seed[0]),
            self.carrier.nearest_branch(1, projected[1], seed[1]),
        ];
        let off = self
            .carrier
            .point(projected)?
            .map_or(0.0, |on_surface| distance(on_curve, on_surface));
        Ok(Some((self.node(t, projected)?, off)))
    }
}

/// The spline through `nodes` over `[0, 1]`, in proportion to their
/// edge-curve parameters.
fn unit_spline(nodes: &[TraceNode]) -> Option<DerivedPcurve> {
    let (first, last) = (nodes.first()?, nodes.last()?);
    let span = last.t - first.t;
    if !(span.is_finite() && span != 0.0) {
        return None;
    }
    let nodes: Vec<TraceNode> = nodes
        .iter()
        .map(|node| TraceNode {
            t: (node.t - first.t) / span,
            uv: node.uv,
            tangent: node
                .tangent
                .map(|tangent| Point2::new(tangent.u * span, tangent.v * span)),
        })
        .collect();
    let curve = spline(&nodes)?;
    Some(DerivedPcurve {
        control_points: curve
            .control_points()
            .into_iter()
            .map(|point| [point.u, point.v])
            .collect(),
        knots: curve.knots().iter().copied().collect(),
    })
}

#[cfg(test)]
mod tests;
