// SPDX-License-Identifier: Apache-2.0
//! The image of an edge that is no line in the parameters of its surface: a
//! cubic spline that stays within a distance of the edge.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::{curve_point, curve_tangent};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::pcurve::trace::{
    parameter_rate, spline, trace, TraceLimits, TraceNode, TraceSpan,
};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::revolved::{RevolvedForm, RevolvedProfile};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::period::nearest_turn;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;

use crate::writer::reached::{poles, MAX_GAP_MM};

/// The parts of a span at whose ends the finished image is measured.
const PARTS: u32 = 8;
/// The distance from the curve, as a multiple of the limit, that the finished
/// image can have between the places that the trace measured.
const SLACK: f64 = 2.0;
/// The spans that a trace starts from.
const SPANS: u32 = 8;
const DEPTH: u32 = 16;
// resource-cap: MAX_NODES = N
const MAX_NODES: usize = 1 << 12;

/// An edge on a surface of revolution.
struct OnForm<'a, 'ctx, 'arena> {
    admission: EvaluationAdmission<'ctx, 'arena>,
    form: RevolvedForm,
    curve: &'a SolvedCurveGeometry,
    /// The distance from a pole within which an edge ends there.
    reach: f64,
}

/// The first places of a trace, and the widest distance from a pole to an end
/// that lies there.
type FirstNodes = (Vec<TraceNode>, f64);

fn place(form: &RevolvedForm, uv: Point2) -> Point3 {
    let ratio = match form.profile {
        RevolvedProfile::Ruled { ratio, .. } => ratio,
        RevolvedProfile::Circular { .. } => 1.0,
    };
    let (sine, cosine) = uv.u.sin_cos();
    let radial = form.x.scale(cosine) + form.y.scale(ratio * sine);
    form.origin + radial.scale(form.radius_at(uv.v)) + form.z.scale(form.height_at(uv.v))
}

/// The parameters of the point of `form` beside `point`, nearest to `near`. The
/// angle is absent on the axis.
fn parameters(form: &RevolvedForm, point: Point3, near: Option<Point2>) -> (Option<f64>, f64) {
    let offset = point.vector_from(form.origin);
    let (x, height) = (offset.dot(form.x), offset.dot(form.z));
    let y = offset.dot(form.y);
    let turned = |value: f64, near: Option<f64>| match near {
        Some(near) => nearest_turn(value, near, TAU),
        None => value,
    };
    let (y, side, v) = match form.profile {
        RevolvedProfile::Ruled {
            radius,
            slope,
            ratio,
        } => {
            let side = form.radius_at(height);
            // The nearest point of a cone is not at the height of the point.
            let v = if ratio == 1.0 {
                let across = x.hypot(y).copysign(side) - radius;
                slope.mul_add(across, height) / slope.mul_add(slope, 1.0)
            } else {
                height
            };
            (y / ratio, side, v)
        }
        RevolvedProfile::Circular { offset, radius } => {
            let side = if offset == 0.0 { radius } else { offset };
            let across = x.hypot(y).copysign(side) - offset;
            let v = (height / radius).atan2(across / radius);
            (y, side, turned(v, near.map(|near| near.v)))
        }
    };
    let angle = (y * side.signum()).atan2(x * side.signum());
    let known = !form.is_pole(v);
    (known.then(|| turned(angle, near.map(|near| near.u))), v)
}

impl OnForm<'_, '_, '_> {
    fn point(&self, t: f64) -> Result<Option<Point3>, ResourceLimit> {
        let point = curve_point(self.admission, self.curve, t);
        Ok(finite_or_refusal(point)?.map(FinitePoint3::get))
    }

    fn node(&self, t: f64, uv: Point2) -> Result<TraceNode, ResourceLimit> {
        let form = &self.form;
        let (sine, cosine) = uv.u.sin_cos();
        let (ratio, [across, up]) = match form.profile {
            RevolvedProfile::Ruled { slope, ratio, .. } => (ratio, [slope, 1.0]),
            RevolvedProfile::Circular { radius, .. } => {
                let (sine, cosine) = uv.v.sin_cos();
                (1.0, [-radius * sine, radius * cosine])
            }
        };
        let radial = form.x.scale(cosine) + form.y.scale(ratio * sine);
        let around = form.y.scale(ratio * cosine) - form.x.scale(sine);
        let partials: [Vector3; 2] = [
            around.scale(form.radius_at(uv.v)),
            radial.scale(across) + form.z.scale(up),
        ];
        let along = finite_or_refusal(curve_tangent(self.admission, self.curve, t))?;
        let tangent = along
            .filter(|_| !form.is_pole(uv.v))
            .and_then(|along| parameter_rate(partials, along.get()));
        Ok(TraceNode {
            tangent,
            ..TraceNode::new(t, uv)
        })
    }

    fn gap(&self, span: &TraceSpan, fraction: f64) -> Result<f64, ResourceLimit> {
        let on_curve = self.point(span.parameter(fraction))?;
        Ok(on_curve.map_or(0.0, |point| {
            place(&self.form, span.point(fraction)).distance(point)
        }))
    }

    fn middle(&self, span: &TraceSpan) -> Result<Option<(TraceNode, f64)>, ResourceLimit> {
        let t = span.parameter(0.5);
        let Some(point) = self.point(t)? else {
            return Ok(None);
        };
        let (Some(u), v) = parameters(&self.form, point, Some(span.point(0.5))) else {
            return Ok(None);
        };
        let uv = Point2::new(u, v);
        let off = place(&self.form, uv).distance(point);
        Ok(Some((self.node(t, uv)?, off)))
    }

    /// Whether the cubic between two places of the finished image stays within
    /// `limit` of the curve, apart from the distance of the curve to the surface,
    /// and does not turn around a pole that the curve goes through.
    fn follows(&self, span: &TraceSpan, limit: f64) -> Result<bool, ResourceLimit> {
        let [start, .., end] = span.poles;
        let beside_axis = [start, end]
            .iter()
            .any(|uv| self.form.radius_at(uv.v).abs() <= MAX_GAP_MM);
        if beside_axis && (end.u - start.u).abs() > FRAC_PI_2 {
            return Ok(false);
        }
        let (mut widest, mut off): (f64, f64) = (0.0, 0.0);
        for part in 1..PARTS {
            let fraction = f64::from(part) / f64::from(PARTS);
            let Some(point) = self.point(span.parameter(fraction))? else {
                return Ok(false);
            };
            let uv = span.point(fraction);
            widest = widest.max(place(&self.form, uv).distance(point));
            let (u, v) = parameters(&self.form, point, Some(uv));
            let nearest = Point2::new(u.unwrap_or(uv.u), v);
            off = off.max(place(&self.form, nearest).distance(point));
        }
        Ok(off <= MAX_GAP_MM && widest <= SLACK.mul_add(limit, off))
    }

    /// `nodes` with one more at the middle of each span that does not follow the
    /// curve. `None` where such a middle has no place on the surface.
    fn finer(
        &self,
        nodes: &[TraceNode],
        limit: f64,
    ) -> Result<Option<Vec<TraceNode>>, ResourceLimit> {
        let mut finer = Vec::new();
        finer.extend(nodes.first());
        for ends in nodes.windows(2) {
            let span = TraceSpan::between(&ends[0], &ends[1]);
            if !self.follows(&span, limit)? {
                let Some((middle, _)) = self.middle(&span)? else {
                    return Ok(None);
                };
                finer.push(middle);
            }
            finer.push(ends[1]);
        }
        Ok(Some(finer))
    }

    /// The first places of a trace. An end at a pole takes the angle of its
    /// neighbour. `None` where one of them is at a pole between the ends or off the
    /// surface.
    fn first_nodes(&self, [start, end]: [f64; 2]) -> Result<Option<FirstNodes>, ResourceLimit> {
        let mut beside_pole: f64 = 0.0;
        let mut places: Vec<(f64, Option<f64>, f64)> = Vec::new();
        let mut near = None;
        for part in 0..=SPANS {
            let t = if part == SPANS {
                end
            } else {
                (end - start).mul_add(f64::from(part) / f64::from(SPANS), start)
            };
            let Some(point) = self.point(t)? else {
                return Ok(None);
            };
            let (mut u, mut v) = parameters(&self.form, point, near);
            if part == 0 || part == SPANS {
                let pole = poles(&self.form)
                    .map(|(height, pole)| (height, pole.distance(point)))
                    .find(|(_, gap)| *gap <= self.reach);
                if let Some((height, gap)) = pole {
                    (u, v) = (None, height);
                    beside_pole = beside_pole.max(gap);
                }
            }
            if u.is_none() && part != 0 && part != SPANS {
                return Ok(None);
            }
            if let Some(u) = u {
                near = Some(Point2::new(u, v));
            }
            places.push((t, u, v));
        }
        let mut nodes = Vec::new();
        for (at, &(t, u, v)) in places.iter().enumerate() {
            let beside = if at == 0 {
                places.get(1)
            } else {
                places.get(at - 1)
            };
            let Some(u) = u.or_else(|| beside.and_then(|beside| beside.1)) else {
                return Ok(None);
            };
            let uv = Point2::new(u, v);
            if (self.point(t)?).is_none_or(|on| place(&self.form, uv).distance(on) > MAX_GAP_MM) {
                return Ok(None);
            }
            nodes.push(self.node(t, uv)?);
        }
        Ok(Some((nodes, beside_pole)))
    }
}

/// The image of `curve` over `range` on `form`, within `gap` of the curve where
/// the curve is that near to the surface. An end within `reach` of a pole is at
/// the pole. `None` for a curve off the surface, and for one that goes through a
/// pole between its ends.
pub(super) fn traced(
    admission: EvaluationAdmission<'_, '_>,
    form: RevolvedForm,
    curve: &SolvedCurveGeometry,
    range: [f64; 2],
    [gap, reach]: [f64; 2],
) -> Result<Option<PcurveGeometry>, ResourceLimit> {
    let edge = OnForm {
        admission,
        form,
        curve,
        reach,
    };
    let Some((mut nodes, beside_pole)) = edge.first_nodes(range)? else {
        return Ok(None);
    };
    let limits = TraceLimits {
        gap: gap.max(beside_pole),
        depth: DEPTH,
        nodes: MAX_NODES,
    };
    for _ in 0..DEPTH {
        let trace = trace(
            &nodes,
            limits,
            |span, at| edge.gap(span, at),
            |span| edge.middle(span),
        )?;
        if trace.nodes.len() >= MAX_NODES || trace.off > MAX_GAP_MM {
            return Ok(None);
        }
        // The trace measures a span at three places, and keeps one that it
        // cannot divide whatever its gap.
        let Some(finer) = edge.finer(&trace.nodes, limits.gap)? else {
            return Ok(None);
        };
        if finer.len() == trace.nodes.len() {
            return Ok(spline(&finer).map(|nurbs| PcurveGeometry::Nurbs { nurbs }));
        }
        nodes = finer;
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
