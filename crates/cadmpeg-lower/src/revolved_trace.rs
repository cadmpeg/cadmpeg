// SPDX-License-Identifier: Apache-2.0
//! The parameter curve that a writer computes for an edge that follows no
//! parameter line of its surface of revolution.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::FRAC_PI_2;

use cadmpeg_core::decode::ResourceLimit;

use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::{curve_point, surface_point};
use cadmpeg_ir::eval::{
    analytic_surface_parameters_solved, curve_derivative, finite_or_refusal, surface_partials,
    CurveDerivative,
};
use cadmpeg_ir::geometry::pcurve::trace::{
    parameter_rate, spline, trace, TraceLimits, TraceNode, TraceSpan,
};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::geometry::revolved::RevolvedForm;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::period::nearest_turn;
use cadmpeg_ir::math::Point2;

/// The part of the tolerance that the gap of a span may use. The rest is for
/// the distance between the edge and its surface.
const GAP_SHARE: f64 = 0.1;
const DIVISIONS: u32 = 16;
/// The numbers of first steps over each knot span, until no step turns by more
/// than a quarter.
const FIRST_STEPS: [u32; 3] = [4, 32, 256];
// resource-cap: MAX_TRACE_NODES = N
const MAX_TRACE_NODES: usize = 1 << 13;
const CHECKS: [f64; 3] = [0.25, 0.5, 0.75];

struct Edge<'a, 'ctx, 'arena> {
    admission: EvaluationAdmission<'ctx, 'arena>,
    surface: &'a SolvedSurfaceGeometry,
    form: RevolvedForm,
    curve: &'a SolvedCurveGeometry,
}

/// The cubic pcurve over `range` of `curve`, an edge on `surface`, whose image
/// is within `tolerance` of the edge at each checked parameter.
///
/// `None` for a surface that is not one of revolution, for an edge that leaves
/// it by more than `tolerance`, and for one that passes a pole or an apex
/// between its ends.
///
/// # Errors
///
/// Returns [`ResourceLimit`] when an evaluation refuses to continue.
pub fn revolved_trace(
    admission: EvaluationAdmission<'_, '_>,
    surface: &SolvedSurfaceGeometry,
    curve: &SolvedCurveGeometry,
    range: [f64; 2],
    tolerance: f64,
) -> Result<Option<PcurveNurbs>, ResourceLimit> {
    let Some(form) = RevolvedForm::of(surface) else {
        return Ok(None);
    };
    let edge = Edge {
        admission,
        surface,
        form,
        curve,
    };
    let Some(nodes) = edge.first_nodes(range)? else {
        return Ok(None);
    };
    let limits = TraceLimits {
        gap: GAP_SHARE * tolerance,
        depth: DIVISIONS,
        nodes: MAX_TRACE_NODES,
    };
    let traced = trace(
        &nodes,
        limits,
        |span, fraction| edge.gap(span, fraction),
        |span| edge.middle(span),
    )?;
    for pair in traced.nodes.windows(2) {
        let span = TraceSpan::between(&pair[0], &pair[1]);
        for fraction in CHECKS {
            if edge.gap(&span, fraction)? > tolerance {
                return Ok(None);
            }
        }
    }
    Ok(spline(&traced.nodes))
}

impl Edge<'_, '_, '_> {
    /// The surface parameters of the edge at `t`, on the turn of `near`. The
    /// angle is that of `near` where the section is a point.
    fn parameters(&self, t: f64, near: Point2) -> Result<Option<(Point2, bool)>, ResourceLimit> {
        let Some(point) = finite_or_refusal(curve_point(self.admission, self.curve, t))? else {
            return Ok(None);
        };
        let Some(uv) = analytic_surface_parameters_solved(self.surface, point.get()) else {
            return Ok(None);
        };
        let uv = uv.get();
        let [u_period, v_period] = self.surface.parameter_periods();
        let turned = |value: f64, near: f64, period: Option<f64>| {
            period.map_or(value, |period| nearest_turn(value, near, period))
        };
        let v = turned(uv.v, near.v, v_period);
        let at_pole = self.form.is_pole(v);
        let u = if at_pole {
            near.u
        } else {
            turned(uv.u, near.u, u_period)
        };
        Ok(Some((Point2::new(u, v), at_pole)))
    }

    fn node(&self, t: f64, (uv, at_pole): (Point2, bool)) -> Result<TraceNode, ResourceLimit> {
        let mut node = TraceNode::new(t, uv);
        if at_pole {
            return Ok(node);
        }
        let partials =
            finite_or_refusal(surface_partials(self.admission, self.surface, uv.u, uv.v))?;
        let along = curve_derivative(self.admission, self.curve, t, CurveDerivative::First);
        if let Some((partials, along)) = partials.zip(finite_or_refusal(along)?) {
            node.tangent = parameter_rate([partials.du.get(), partials.dv.get()], along.get());
        }
        Ok(node)
    }

    fn first_nodes(
        &self,
        [first, last]: [f64; 2],
    ) -> Result<Option<Vec<TraceNode>>, ResourceLimit> {
        let mut breaks = vec![first];
        if let SolvedCurveGeometry::Nurbs(nurbs) = self.curve {
            breaks.extend(
                nurbs
                    .knots()
                    .as_slice()
                    .iter()
                    .filter(|knot| first < **knot && **knot < last),
            );
        }
        breaks.push(last);
        breaks.dedup();
        for steps in FIRST_STEPS {
            if let Some(nodes) = self.nodes_by(&breaks, steps)? {
                return Ok(Some(nodes));
            }
        }
        Ok(None)
    }

    /// The nodes at `breaks` and at `steps` even steps between each two of
    /// them. `None` where a step turns by more than a quarter, or a pole lies
    /// between the ends.
    fn nodes_by(
        &self,
        breaks: &[f64],
        steps: u32,
    ) -> Result<Option<Vec<TraceNode>>, ResourceLimit> {
        let mut parameters = Vec::new();
        for pair in breaks.windows(2) {
            if parameters.len() >= MAX_TRACE_NODES {
                return Ok(None);
            }
            parameters.extend((0..steps).map(|step| {
                (pair[1] - pair[0]).mul_add(f64::from(step) / f64::from(steps), pair[0])
            }));
        }
        parameters.extend(breaks.last());
        let [Some(&start), Some(&second)] = [parameters.first(), parameters.get(1)] else {
            return Ok(None);
        };
        let mut near = Point2::new(0.0, 0.0);
        for t in [second, start] {
            let Some((uv, _)) = self.parameters(t, near)? else {
                return Ok(None);
            };
            near = uv;
        }
        let mut nodes = Vec::with_capacity(parameters.len());
        for (index, t) in parameters.iter().enumerate() {
            let Some(place) = self.parameters(*t, near)? else {
                return Ok(None);
            };
            let (uv, at_pole) = place;
            let inside = index > 0
                && index
                    .checked_add(1)
                    .is_some_and(|next| next < parameters.len());
            if (at_pole && inside) || (uv.u - near.u).abs() > FRAC_PI_2 {
                return Ok(None);
            }
            nodes.push(self.node(*t, place)?);
            near = uv;
        }
        Ok(Some(nodes))
    }

    fn gap(&self, span: &TraceSpan, fraction: f64) -> Result<f64, ResourceLimit> {
        let uv = span.point(fraction);
        let on_edge = curve_point(self.admission, self.curve, span.parameter(fraction));
        let on_surface = surface_point(self.admission, self.surface, uv.u, uv.v);
        Ok(finite_or_refusal(on_edge)?
            .zip(finite_or_refusal(on_surface)?)
            .map_or(f64::INFINITY, |(edge, surface)| {
                edge.get().distance(surface.get())
            }))
    }

    fn middle(&self, span: &TraceSpan) -> Result<Option<(TraceNode, f64)>, ResourceLimit> {
        let t = span.parameter(0.5);
        let Some(place) = self.parameters(t, span.point(0.5))? else {
            return Ok(None);
        };
        let on_edge = finite_or_refusal(curve_point(self.admission, self.curve, t))?;
        let uv = place.0;
        let on_surface =
            finite_or_refusal(surface_point(self.admission, self.surface, uv.u, uv.v))?;
        let Some((edge, surface)) = on_edge.zip(on_surface) else {
            return Ok(None);
        };
        Ok(Some((
            self.node(t, place)?,
            edge.get().distance(surface.get()),
        )))
    }
}

#[cfg(test)]
mod tests;
