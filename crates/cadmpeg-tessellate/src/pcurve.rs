// SPDX-License-Identifier: Apache-2.0
//! Derived pcurves: chains of cubic Hermite spans in the parameter plane of
//! a face, each span mapped onto the surface within a stated distance of the
//! edge curve.

use cadmpeg_ir::eval::{curve_tangent_solved, finite_or_refusal};
use cadmpeg_ir::geometry::pcurve::trace::{
    parameter_rate, spline, trace, TraceLimits, TraceNode, TraceSpan,
};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::index::StandardIndex;
use cadmpeg_ir::math::{Point2, Vector3};

use crate::boundary::{Sampler, Traced};
use crate::plane::{distance, dot, midpoint, Uv};
use crate::refusal::Refusal;
use crate::surface::Carrier;

const PCURVE_DEPTH: u32 = 24;
// resource-cap: MAX_PCURVE_SAMPLES = N
const MAX_PCURVE_SAMPLES: usize = 1 << 16;
const METRIC_CONDITION: f64 = 1e-10;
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

struct Derivation<'s, 'a, 'b, 'c, 'd> {
    sampler: &'s Sampler<'a, 'b>,
    carrier: &'s Carrier<'c, 'd>,
    curve: &'s CurveId,
    solved: Option<&'s SolvedCurveGeometry>,
    range: [f64; 2],
    tolerance: f64,
}

impl Derivation<'_, '_, '_, '_, '_> {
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

    /// `t`, or a parameter just inside the range of the edge where `t` is an
    /// end of it on an inner knot: a spline can have a corner there, and its
    /// tangent is that of the piece past the edge.
    fn inside(&self, geometry: &SolvedCurveGeometry, t: f64) -> f64 {
        const INSET: f64 = 1e-9;
        let [low, high] = self.range;
        let SolvedCurveGeometry::Nurbs(nurbs) = geometry else {
            return t;
        };
        let degree = cadmpeg_core::decode::index_from_u32(nurbs.degree());
        let knots = nurbs.knots().as_slice();
        let corner = knots
            .iter()
            .filter(|knot| (**knot - t).abs() <= INSET)
            .count()
            >= degree
            && knots.first().is_some_and(|first| *first < t)
            && knots.last().is_some_and(|last| *last > t);
        if !corner || (t > low && t < high) {
            return t;
        }
        let inset = (high - low) * DIFFERENCE_STEP;
        if t <= low {
            low + inset
        } else {
            high - inset
        }
    }

    fn curve_tangent(&self, t: f64) -> Result<Option<Vector3>, Refusal> {
        if let Some(geometry) = self.solved {
            let t = self.inside(geometry, t);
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

    fn tangent(&self, t: f64, uv: Uv) -> Result<Option<Uv>, Refusal> {
        let Some(partials) = self.carrier.partials(uv)? else {
            return Ok(None);
        };
        let area = partials.du.cross(partials.dv);
        let square = dot(partials.du, partials.du) * dot(partials.dv, partials.dv);
        let stable = dot(area, area) > METRIC_CONDITION * square;
        if !stable {
            return Ok(None);
        }
        let along = self.curve_tangent(t)?;
        Ok(along
            .and_then(|along| parameter_rate([partials.du, partials.dv], along))
            .map(|rate| [rate.u, rate.v]))
    }

    fn node(&self, t: f64, uv: Uv) -> Result<TraceNode, Refusal> {
        Ok(TraceNode {
            tangent: self
                .tangent(t, uv)?
                .map(|tangent| Point2::new(tangent[0], tangent[1])),
            ..TraceNode::new(t, Point2::new(uv[0], uv[1]))
        })
    }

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

fn unit_spline(nodes: &[TraceNode]) -> Option<DerivedPcurve> {
    let (first, last) = (nodes.first()?, nodes.last()?);
    let span = last.t - first.t;
    if !(span.is_finite() && span != 0.0) {
        return None;
    }
    let nodes: Vec<TraceNode> = nodes
        .iter()
        .map(|node| TraceNode {
            tangent: node
                .tangent
                .map(|tangent| Point2::new(tangent.u * span, tangent.v * span)),
            ..TraceNode::new((node.t - first.t) / span, node.uv)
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
