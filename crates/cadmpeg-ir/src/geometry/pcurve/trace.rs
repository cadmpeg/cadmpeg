// SPDX-License-Identifier: Apache-2.0
//! Cubic pcurves that follow a curve on a surface.
//!
//! A trace starts from places on the curve whose surface parameters are
//! known. Each two neighbours give one cubic Hermite span, and a span that
//! leaves the curve is divided at its middle. The caller owns the curve, the
//! surface and the search for the parameters of a middle.

use super::PcurveNurbs;
use crate::math::solve::least_squares_step;
use crate::math::{Point2, Vector3};
use crate::units::FiniteVector3;

/// Fractions of a span at which it is compared with its curve. An error of
/// odd shape vanishes at the middle and shows at the quarters.
const CHECKS: [f64; 3] = [0.5, 0.25, 0.75];

/// One place of a traced pcurve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TraceNode {
    /// The curve parameter.
    pub t: f64,
    /// The surface parameters of the curve point.
    pub uv: Point2,
    /// The derivative of `uv` by `t`, absent where it has no stable value, as
    /// at a pole. The spans beside such a node are straight.
    pub tangent: Option<Point2>,
}

/// The derivative of the surface parameters of a curve on a surface with the
/// partial derivatives `du` and `dv`, where the curve has the derivative
/// `along`: the step whose image comes closest to `along`. `None` where the
/// partial derivatives give no tangent plane, as at a pole.
#[must_use]
pub fn parameter_rate([du, dv]: [Vector3; 2], along: Vector3) -> Option<Point2> {
    let (u, v) = least_squares_step(FiniteVector3::new(du)?, FiniteVector3::new(dv)?, along)?;
    Some(Point2::new(u.get(), v.get()))
}

/// The cubic between two neighbouring nodes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TraceSpan {
    /// The curve parameters at its ends.
    pub range: [f64; 2],
    /// Its Bezier poles.
    pub poles: [Point2; 4],
}

impl TraceSpan {
    /// The span from `start` to `end`.
    #[must_use]
    pub fn between(start: &TraceNode, end: &TraceNode) -> Self {
        let third = (end.t - start.t) / 3.0;
        let (a, b) = (start.uv, end.uv);
        let inner = match (start.tangent, end.tangent) {
            (Some(from), Some(to)) => [
                Point2::new(a.u + third * from.u, a.v + third * from.v),
                Point2::new(b.u - third * to.u, b.v - third * to.v),
            ],
            _ => {
                let step = Point2::new((b.u - a.u) / 3.0, (b.v - a.v) / 3.0);
                [
                    Point2::new(a.u + step.u, a.v + step.v),
                    Point2::new(b.u - step.u, b.v - step.v),
                ]
            }
        };
        Self {
            range: [start.t, end.t],
            poles: [a, inner[0], inner[1], b],
        }
    }

    /// The curve parameter at `fraction` of the span.
    #[must_use]
    pub fn parameter(&self, fraction: f64) -> f64 {
        let [start, end] = self.range;
        if fraction == 0.5 {
            start.midpoint(end)
        } else {
            start + (end - start) * fraction
        }
    }

    /// The point at `fraction` of the span.
    #[must_use]
    pub fn point(&self, fraction: f64) -> Point2 {
        let rest = 1.0 - fraction;
        self.combined([
            rest * rest * rest,
            3.0 * rest * rest * fraction,
            3.0 * rest * fraction * fraction,
            fraction * fraction * fraction,
        ])
    }

    /// The derivative of the point by the fraction of the span.
    #[must_use]
    pub fn direction(&self, fraction: f64) -> Point2 {
        let rest = 1.0 - fraction;
        self.combined([
            -3.0 * rest * rest,
            3.0 * rest * rest - 6.0 * rest * fraction,
            6.0 * rest * fraction - 3.0 * fraction * fraction,
            3.0 * fraction * fraction,
        ])
    }

    fn combined(&self, weights: [f64; 4]) -> Point2 {
        let along = |coordinate: fn(&Point2) -> f64| {
            weights[0] * coordinate(&self.poles[0])
                + weights[1] * coordinate(&self.poles[1])
                + weights[2] * coordinate(&self.poles[2])
                + weights[3] * coordinate(&self.poles[3])
        };
        Point2::new(along(|pole| pole.u), along(|pole| pole.v))
    }
}

/// Where a trace stops dividing its spans.
#[derive(Debug, Clone, Copy)]
pub struct TraceLimits {
    /// The largest gap of a span.
    pub gap: f64,
    /// The most divisions that lead to one span.
    pub depth: u32,
    /// The most nodes.
    pub nodes: usize,
}

/// The nodes of a trace.
#[derive(Debug, Clone, PartialEq)]
pub struct Trace {
    /// The nodes in the order of the curve.
    pub nodes: Vec<TraceNode>,
    /// The largest distance from an added node to the curve.
    pub off: f64,
}

/// Divide the spans between `nodes` until each follows its curve.
///
/// `gap` gives the distance between the curve and a span at a fraction of
/// that span. `middle` gives the node at the middle of a span, and the
/// distance from the curve to the surface there: no pcurve comes closer than
/// that, so a span whose gap exceeds the limit by no more is not divided. A
/// span without such a node, and a span at a limit of `limits`, stays as it
/// is.
///
/// # Errors
///
/// Returns the first error of `gap` or `middle`.
pub fn trace<E>(
    nodes: &[TraceNode],
    limits: TraceLimits,
    mut gap: impl FnMut(&TraceSpan, f64) -> Result<f64, E>,
    mut middle: impl FnMut(&TraceSpan) -> Result<Option<(TraceNode, f64)>, E>,
) -> Result<Trace, E> {
    let mut out = Trace {
        nodes: Vec::with_capacity(nodes.len()),
        off: 0.0,
    };
    let mut open: Vec<(TraceNode, u32)> = nodes.iter().rev().map(|node| (*node, 0)).collect();
    let Some((mut start, _)) = open.pop() else {
        return Ok(out);
    };
    out.nodes.push(start);
    while let Some((end, depth)) = open.pop() {
        let mut divided = None;
        if depth < limits.depth && out.nodes.len() + open.len() + 1 < limits.nodes {
            let span = TraceSpan::between(&start, &end);
            let mut widest: f64 = 0.0;
            for fraction in CHECKS {
                widest = widest.max(gap(&span, fraction)?);
                if widest > limits.gap {
                    break;
                }
            }
            if widest > limits.gap {
                if let Some((node, off)) = middle(&span)? {
                    out.off = out.off.max(off);
                    if widest > limits.gap + off {
                        divided = Some(node);
                    }
                }
            }
        }
        if let Some(node) = divided {
            open.push((end, depth + 1));
            open.push((node, depth + 1));
        } else {
            out.nodes.push(end);
            start = end;
        }
    }
    Ok(out)
}

/// The clamped cubic pcurve through `nodes`, whose parameters increase, over
/// the parameter of the curve. A node with a tangent between two such nodes
/// joins its spans with a continuous derivative and needs only a double knot.
/// Fewer than two nodes, parameters that do not increase, and a non-finite
/// pole have no pcurve.
#[must_use]
pub fn spline(nodes: &[TraceNode]) -> Option<PcurveNurbs> {
    let (first, last) = (nodes.first()?, nodes.last()?);
    if nodes.len() < 2 || !nodes.windows(2).all(|pair| pair[0].t < pair[1].t) {
        return None;
    }
    let mut poles = Vec::with_capacity(3 * nodes.len() - 2);
    let mut knots = Vec::with_capacity(3 * nodes.len() + 2);
    poles.push(first.uv);
    knots.extend([first.t; 4]);
    for (index, pair) in nodes.windows(2).enumerate() {
        let span = TraceSpan::between(&pair[0], &pair[1]);
        poles.extend([span.poles[1], span.poles[2]]);
        let Some(next) = nodes.get(index + 2) else {
            break;
        };
        let smooth = [&pair[0], &pair[1], next]
            .iter()
            .all(|node| node.tangent.is_some());
        if smooth {
            knots.extend([pair[1].t; 2]);
        } else {
            poles.push(pair[1].uv);
            knots.extend([pair[1].t; 3]);
        }
    }
    poles.push(last.uv);
    knots.extend([last.t; 4]);
    PcurveNurbs::from_checked_lanes(3, knots, poles, None, false).ok()
}

#[cfg(test)]
mod tests;
