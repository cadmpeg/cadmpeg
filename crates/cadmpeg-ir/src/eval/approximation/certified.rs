// SPDX-License-Identifier: Apache-2.0
use super::{keep_refusal, FitBudget, FitEvaluation, MAX_PATCHES};
use crate::eval::model_curve_point_by_id;
use crate::geometry::analytic::{EllipseCurve, LineCurve, PrincipalAxes};
use crate::geometry::curve_payloads::ProjectionCurvePayload;
use crate::geometry::nurbs::{linear_knots, NurbsCurve, NurbsPoles3};
use crate::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use crate::ids::CurveId;
use crate::index::{ModelIndex, StandardIndex};
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};
use crate::scalar::{OrthonormalFrame3, UnitVector3};

mod source_bounds;

/// Outcome of [`certified_polyline`].
pub enum CertifiedPolylineOutcome {
    /// A degree-1 spline covering the domain within the tolerance.
    Solved(NurbsCurve),
    /// The span budget or subdivision resolution refused the polyline.
    Refused,
    /// No bound could be produced for a span.
    Unbounded,
}

/// Builds a degree-1 B-spline polyline over `range` starting from `breaks`:
/// pops spans from a stack, checks `bound`, halves until within `tolerance` or
/// `max_spans` is hit, and returns the resulting curve over `parameters`.
pub fn certified_polyline<S, C>(
    ctx: &mut C,
    range: [f64; 2],
    initial: Vec<([f64; 2], S)>,
    max_spans: usize,
    tolerance: f64,
    mut eval: impl FnMut(&mut C, f64) -> Option<Point3>,
    mut bound: impl FnMut(&mut C, [f64; 2], &S) -> CertifiedBound,
) -> CertifiedPolylineOutcome
where
    S: Copy,
{
    let mut spans = initial.len();
    if spans > max_spans {
        return CertifiedPolylineOutcome::Refused;
    }
    let mut pending = initial;
    let Some(start) = eval(ctx, range[0]) else {
        return CertifiedPolylineOutcome::Refused;
    };
    let mut points = vec![start];
    let mut parameters = vec![range[0]];
    while let Some(([a, b], state)) = pending.pop() {
        let h = b - a;
        let middle = f64::midpoint(a, b);
        if h <= 0.0 || middle == a || middle == b {
            return CertifiedPolylineOutcome::Refused;
        }
        match bound(ctx, [a, b], &state) {
            CertifiedBound::Value(value) if value.is_finite() && value <= tolerance => {
                let Some(end) = eval(ctx, b) else {
                    return CertifiedPolylineOutcome::Refused;
                };
                points.push(end);
                parameters.push(b);
            }
            CertifiedBound::Value(_) => {
                if spans >= max_spans {
                    return CertifiedPolylineOutcome::Refused;
                }
                let Some(next) = spans.checked_add(1) else {
                    return CertifiedPolylineOutcome::Refused;
                };
                spans = next;
                pending.push(([middle, b], state));
                pending.push(([a, middle], state));
            }
            CertifiedBound::Refused => return CertifiedPolylineOutcome::Refused,
            CertifiedBound::Unbounded => return CertifiedPolylineOutcome::Unbounded,
        }
    }
    let knots = linear_knots(parameters);
    match NurbsCurve::new(1, knots, NurbsPoles3::Polynomial { points }, false) {
        Ok(curve) => CertifiedPolylineOutcome::Solved(curve),
        Err(_) => CertifiedPolylineOutcome::Refused,
    }
}

/// Result of checking a span's certified chord bound.
pub enum CertifiedBound {
    /// Upper bound on chord deviation over the span.
    Value(f64),
    /// Evaluation or budget refused the span.
    Refused,
    /// No bound exists for the span.
    Unbounded,
}

pub(super) fn fit(
    index: &ModelIndex<'_>,
    projection: &ProjectionCurvePayload,
    range: [f64; 2],
    tolerance: f64,
    evaluation: &FitEvaluation<'_>,
    budget: &mut FitBudget,
    owner: &CurveId,
) -> Option<SolvedCurveGeometry> {
    let source = projection.source();
    let source_geometry = index
        .curves(source.as_str(), StandardIndex)?
        .geometry
        .solved()?;
    let mut supports = projection
        .context()
        .sides()
        .iter()
        .filter_map(|side| side.surface.as_ref());
    let support = supports.next()?;
    if supports.next().is_some() {
        return None;
    }
    let surface = index
        .surfaces(support.as_str(), StandardIndex)?
        .geometry
        .solved()?;
    let analytic_bounds = match source_geometry {
        SolvedCurveGeometry::Line(_) => [1.0, 0.0],
        SolvedCurveGeometry::Circle(c) => [c.radius().get(); 2],
        SolvedCurveGeometry::Ellipse(c) => [c.major_radius().get(); 2],
        SolvedCurveGeometry::Nurbs(_) => [0.0; 2],
        _ => return None,
    };
    let mut evaluate = |curve: &CurveId, t| {
        budget.take_sample()?;
        let point = keep_refusal(
            &evaluation.refusal,
            evaluation
                .admission()
                .within_work_slice(&evaluation.work, |admission| {
                    model_curve_point_by_id(admission, index, curve, t)
                }),
        );
        evaluation.settle(1);
        point.map(crate::scalar::FinitePoint3::get)
    };
    let mut breaks = vec![range[0]];
    if let SolvedCurveGeometry::Nurbs(curve) = source_geometry {
        let domain = crate::geometry::nurbs::nurbs_curve_parameter_domain(curve)?.endpoints();
        if range[0] < domain[0] || range[1] > domain[1] {
            return None;
        }
        for &knot in curve.knots().as_slice() {
            if knot > range[0] && knot < range[1] && breaks.last() != Some(&knot) {
                breaks.push(knot);
            }
        }
    }
    breaks.push(range[1]);
    if breaks.len() > MAX_PATCHES {
        return None;
    }
    let mut nets = None;
    let mut pending = Vec::new();
    for piece in breaks.windows(2).rev() {
        let range = [piece[0], piece[1]];
        let bounds = if let SolvedCurveGeometry::Nurbs(curve) = source_geometry {
            if !evaluation
                .work
                .charge_by(curve.pole_count().checked_mul(16)?)
            {
                return None;
            }
            if nets.is_none() {
                nets = Some(source_bounds::prepare(curve)?);
            }
            nets.as_ref()?.on_span(range)?
        } else {
            analytic_bounds
        };
        pending.push((range, bounds));
    }
    let CertifiedPolylineOutcome::Solved(curve) = certified_polyline(
        &mut evaluate,
        range,
        pending,
        MAX_PATCHES,
        tolerance,
        |evaluate, t| evaluate(owner, t),
        |evaluate, [a, b], &bounds| {
            let [speed, acceleration] = bounds;
            let h = b - a;
            let middle = f64::midpoint(a, b);
            let Some(point) = evaluate(source, middle) else {
                return CertifiedBound::Refused;
            };
            let reach = speed * h * 0.5;
            let bound = match surface {
                SolvedSurfaceGeometry::Plane(_) => acceleration,
                SolvedSurfaceGeometry::Sphere(s) => {
                    let lower = point.distance(s.center().get()) - reach;
                    if lower <= 0.0 {
                        f64::INFINITY
                    } else {
                        s.radius().get().abs()
                            * (acceleration / lower + 3.0 * speed * speed / (lower * lower))
                    }
                }
                SolvedSurfaceGeometry::Cylinder(s) => {
                    let axis = *s.frame().axis().as_raw();
                    let delta = point.vector_from(s.origin().get());
                    let lower = delta.cross(axis).norm() - reach;
                    if lower <= 0.0 {
                        f64::INFINITY
                    } else {
                        acceleration
                            + s.radius().get().abs()
                                * (acceleration / lower + 3.0 * speed * speed / (lower * lower))
                    }
                }
                SolvedSurfaceGeometry::Cone(s) if s.ratio().get() == 1.0 => {
                    let axis = *s.frame().axis().as_raw();
                    let delta = point.vector_from(s.origin().get());
                    let height = delta.dot(axis);
                    let radial = (delta - axis.scale(height)).norm();
                    let lower = radial - reach;
                    let slope = s.half_angle().get().portable_tan();
                    let denominator = 1.0 + slope * slope;
                    let radius =
                        (s.radius().get() + slope * height + slope * slope * radial) / denominator;
                    let meridian = s.radius().get() + slope * height;
                    if lower <= 0.0
                        || radius <= reach * (1.0 + slope.abs())
                        || meridian <= slope.abs() * reach
                    {
                        f64::INFINITY
                    } else {
                        let turn = speed * speed / lower;
                        let direction = acceleration / lower + 3.0 * turn / lower;
                        acceleration
                            + (slope.abs() * (2.0 * acceleration + 3.0 * turn)
                                + (meridian + slope.abs() * reach) * direction)
                                / denominator
                    }
                }
                _ => return CertifiedBound::Unbounded,
            };
            CertifiedBound::Value(bound * h * h / 8.0)
        },
    ) else {
        return None;
    };
    let points = curve.pole_count();
    budget.largest_grid = budget.largest_grid.max(points);
    budget.poles = budget.poles.checked_sub(points)?;
    Some(SolvedCurveGeometry::Nurbs(curve))
}

pub(super) fn conic(
    surface: &SolvedSurfaceGeometry,
    center: Point3,
    frame: &OrthonormalFrame3,
    major: f64,
    minor: f64,
) -> Option<SolvedCurveGeometry> {
    let SolvedSurfaceGeometry::Plane(plane) = surface else {
        return None;
    };
    let normal = *plane.frame().axis();
    let flatten = |v: Vector3| normal.perpendicular_part(v);
    let u = flatten(frame.reference().as_raw().scale(major));
    let v = flatten(
        frame
            .axis()
            .as_raw()
            .cross(*frame.reference().as_raw())
            .scale(minor),
    );
    let center = surface.nearest_point(center)?.get();
    let PrincipalAxes {
        major: direction,
        minor: other,
        ..
    } = PrincipalAxes::of_conjugate(u, v);
    let major = direction.norm();
    let minor = other.norm().min(major);
    let major_direction = *UnitVector3::normalized(direction)?.as_raw();
    if minor == 0.0 {
        return Some(SolvedCurveGeometry::Line(
            LineCurve::try_new(center, major_direction).ok()?,
        ));
    }
    let minor_direction = *UnitVector3::normalized(other)?.as_raw();
    Some(SolvedCurveGeometry::Ellipse(
        EllipseCurve::try_new(
            center,
            major_direction.cross(minor_direction),
            major_direction,
            major,
            minor,
        )
        .ok()?,
    ))
}
