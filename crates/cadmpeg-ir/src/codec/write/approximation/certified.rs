// SPDX-License-Identifier: Apache-2.0
use super::{keep_refusal, FitBudget, FitEvaluation, MAX_PATCHES};
use crate::eval::model_curve_point_by_id;
use crate::geometry::analytic::{EllipseCurve, LineCurve};
use crate::geometry::curve_offsets::{CurveOffsetRange, OffsetSide};
use crate::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use crate::geometry::procedural_curves::ProceduralCurveDefinition;
use crate::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use crate::ids::CurveId;
use crate::index::{ModelIndex, StandardIndex};
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};
use crate::units::{OrthonormalFrame3, UnitVector3};

mod source_bounds;

pub(super) fn fit(
    index: &ModelIndex<'_>,
    definition: &ProceduralCurveDefinition,
    range: [f64; 2],
    tolerance: f64,
    evaluation: &FitEvaluation<'_>,
    budget: &mut FitBudget,
    owner: &CurveId,
) -> Option<SolvedCurveGeometry> {
    let source = match definition {
        ProceduralCurveDefinition::Projection(p) => p.source(),
        ProceduralCurveDefinition::Offset(p) => p.source(),
        _ => return None,
    };
    let source_geometry = index
        .curves(source.as_str(), StandardIndex)?
        .geometry
        .solved()?;
    let analytic_bounds = match source_geometry {
        SolvedCurveGeometry::Line(_) => (1.0, 0.0, 0.0, 1.0),
        SolvedCurveGeometry::Circle(c) => (
            c.radius().get(),
            c.radius().get(),
            c.radius().get(),
            c.radius().get(),
        ),
        SolvedCurveGeometry::Ellipse(c) => (
            c.major_radius().get(),
            c.major_radius().get(),
            c.major_radius().get(),
            c.minor_radius().get(),
        ),
        SolvedCurveGeometry::Nurbs(_) => (0.0, 0.0, 0.0, 0.0),
        _ => return None,
    };
    let mut evaluate = |curve: &CurveId, t| {
        budget.samples = budget.samples.checked_sub(1)?;
        let point = keep_refusal(
            &evaluation.refusal,
            evaluation
                .admission()
                .within_work_slice(&evaluation.work, |admission| {
                    model_curve_point_by_id(admission, index, curve, t)
                }),
        );
        evaluation.settle(1);
        point.map(crate::units::FinitePoint3::get)
    };
    let mut breaks = vec![range[0]];
    if let SolvedCurveGeometry::Nurbs(curve) = source_geometry {
        let domain = crate::eval::nurbs_curve_parameter_domain(curve)?.endpoints();
        if range[0] < domain[0] || range[1] > domain[1] {
            return None;
        }
        if matches!(definition, ProceduralCurveDefinition::Offset(_)) {
            let degree = usize::try_from(curve.degree()).ok()?;
            if degree == 0
                || curve.knots().as_slice().windows(degree).any(|knots| {
                    knots[0] > range[0]
                        && (knots[0] < range[1] || (knots[0] == range[1] && range[1] < domain[1]))
                        && knots[0] == knots[degree - 1]
                })
            {
                return None;
            }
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
            let [speed, acceleration, jerk] = nets.as_ref()?.on_span(range)?;
            (speed, acceleration, jerk, 0.0)
        } else {
            analytic_bounds
        };
        pending.push((range, bounds));
    }
    let mut points = vec![evaluate(owner, range[0])?];
    let mut parameters = vec![range[0]];
    while let Some(([a, b], bounds)) = pending.pop() {
        let (speed, acceleration, jerk, minimum_speed) = bounds;
        let h = b - a;
        let middle = f64::midpoint(a, b);
        if h <= 0.0 || middle == a || middle == b {
            return None;
        }
        let bound = match definition {
            ProceduralCurveDefinition::Offset(p) => {
                if matches!(p.range(), Some(CurveOffsetRange::Variable { .. })) {
                    return None;
                }
                let OffsetSide::PlaneNormal { normal } = p.side() else {
                    return None;
                };
                let lower = if let SolvedCurveGeometry::Nurbs(_) = source_geometry {
                    let first = evaluate(source, a)?;
                    let last = evaluate(source, b)?;
                    normal
                        .get()
                        .cross(last.vector_from(first).scale(1.0 / h))
                        .norm()
                        - acceleration * h * 0.5
                } else {
                    let axis = match source_geometry {
                        SolvedCurveGeometry::Ellipse(c) => *c.frame().axis().as_raw(),
                        SolvedCurveGeometry::Circle(c) => *c.frame().axis().as_raw(),
                        _ => return None,
                    };
                    if normal.get().cross(axis).norm() > f64::EPSILON {
                        return None;
                    }
                    minimum_speed
                };
                if lower <= 0.0 {
                    f64::INFINITY
                } else {
                    acceleration
                        + p.distance().get().abs()
                            * (jerk / lower + 3.0 * acceleration * acceleration / (lower * lower))
                }
            }
            ProceduralCurveDefinition::Projection(p) => {
                let mut supports = p
                    .context()
                    .sides()
                    .iter()
                    .filter_map(|s| s.surface.as_ref());
                let support = supports.next()?;
                if supports.next().is_some() {
                    return None;
                }
                let surface = index
                    .surfaces(support.as_str(), StandardIndex)?
                    .geometry
                    .solved()?;
                let point = evaluate(source, middle)?;
                let reach = speed * h * 0.5;
                match surface {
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
                        let lower = (delta - axis.scale(delta.dot(axis))).norm() - reach;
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
                        let radius = (s.radius().get() + slope * height + slope * slope * radial)
                            / denominator;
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
                    _ => return None,
                }
            }
            _ => return None,
        };
        if bound.is_finite() && bound * h * h / 8.0 <= tolerance {
            points.push(evaluate(owner, b)?);
            parameters.push(b);
        } else {
            if points.len() + pending.len() >= MAX_PATCHES {
                return None;
            }
            pending.push(([middle, b], bounds));
            pending.push(([a, middle], bounds));
        }
    }
    budget.largest_grid = budget.largest_grid.max(points.len());
    budget.poles = budget.poles.checked_sub(points.len())?;
    let mut knots = vec![range[0]];
    knots.extend(parameters);
    knots.push(range[1]);
    Some(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(1, knots, NurbsPoles3::Polynomial { points }, false).ok()?,
    ))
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
    let normal = *plane.frame().axis().as_raw();
    let flatten = |v: Vector3| v - normal.scale(v.dot(normal));
    let u = flatten(frame.reference().as_raw().scale(major));
    let v = flatten(
        frame
            .axis()
            .as_raw()
            .cross(*frame.reference().as_raw())
            .scale(minor),
    );
    let center = crate::eval::projected_curve::project(surface, center)?.get();
    let angle = 0.5 * (2.0 * u.dot(v)).portable_atan2(u.dot(u) - v.dot(v));
    let (sin, cos) = angle.portable_sin_cos();
    let direction = u.scale(cos) + v.scale(sin);
    let other = v.scale(cos) - u.scale(sin);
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
