// SPDX-License-Identifier: Apache-2.0
//! The pcurve relations that the closed form of their carriers proves.
//!
//! A pcurve line along which one parameter of an analytic or NURBS surface is
//! constant, a pcurve line, circle, or NURBS on a plane, and a constant-parameter
//! NURBS pcurve on an analytic, NURBS, or axis-revolved surface have a global
//! closed-form model-space image. Comparing that image with the edge curve proves
//! every point of the edge, which a finite set of samples does not.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::{finite_or_refusal, model_curve_point_by_id, nurbs_surface_isocurve};
use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::isoline::Isoline;
use cadmpeg_ir::geometry::nurbs::bezier::{binomial, homogeneous_spans, HomogeneousBezierSpan};
use cadmpeg_ir::geometry::nurbs::nurbs_domain_knots;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, SurfaceParameterAxis};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::sameness::ParameterRelation;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::transform::Transform2;

use super::EPS_TOPOLOGY_READ_EXACT_GEOMETRY;

const ALGEBRAIC_PROOF_DEGREE_LIMIT: usize = 16;

pub(super) struct PcurveModelProof<'a, 'ir> {
    pub(super) index: &'a ModelIndex<'ir>,
    pub(super) surface_id: &'a SurfaceId,
    pub(super) surface: &'a SurfaceGeometry,
    pub(super) pcurve: &'a PcurveGeometry,
    pub(super) pcurve_ends: [f64; 2],
    pub(super) curve: &'a CurveGeometry,
    pub(super) bound: f64,
}

enum Image {
    Line {
        direction: Vector3,
    },
    Circle {
        center: Point3,
        axis: Vector3,
        radius: f64,
    },
}

#[cfg(test)]
pub(super) fn is_curve(
    surface: &SurfaceGeometry,
    pcurve: &PcurveGeometry,
    curve: &CurveGeometry,
    bound: f64,
) -> bool {
    let (SurfaceGeometry::Solved(surface), CurveGeometry::Solved(curve)) = (surface, curve) else {
        return false;
    };
    is_solved_curve(surface, pcurve, curve, bound)
}

pub(super) fn is_curve_in_model(
    proof: &PcurveModelProof<'_, '_>,
    ctx: &DecodeContext<'_>,
) -> Result<bool, ResourceLimit> {
    let CurveGeometry::Solved(curve) = proof.curve else {
        return Ok(false);
    };
    if let SurfaceGeometry::Solved(solved_surface) = proof.surface {
        if is_solved_curve(solved_surface, proof.pcurve, curve, proof.bound) {
            return Ok(true);
        }
        if let SolvedSurfaceGeometry::Nurbs(nurbs_surface) = solved_surface {
            return is_nurbs_surface_isocurve(
                nurbs_surface,
                proof.pcurve,
                proof.pcurve_ends,
                curve,
                proof.bound,
                ctx,
            );
        }
        return Ok(false);
    }
    if let Some(ProceduralSurfaceDefinition::AxisRevolution(revolution)) = proof
        .index
        .procedural_surface_for_surface(proof.surface_id.as_str(), cadmpeg_ir::index::StandardIndex)
        .map(cadmpeg_ir::geometry::ProceduralSurface::definition)
    {
        return is_axis_revolution_circle(
            proof.index,
            revolution,
            proof.pcurve,
            curve,
            proof.bound,
            ctx,
        );
    }
    Ok(false)
}

fn is_solved_curve(
    surface: &SolvedSurfaceGeometry,
    pcurve: &PcurveGeometry,
    curve: &SolvedCurveGeometry,
    bound: f64,
) -> bool {
    if let (SolvedSurfaceGeometry::Plane(plane), PcurveGeometry::Nurbs { nurbs }) =
        (surface, pcurve)
    {
        return match curve {
            SolvedCurveGeometry::Line(line) => plane_nurbs_is_line(plane, nurbs, line, bound),
            SolvedCurveGeometry::Circle(circle) => {
                plane_nurbs_is_circle(plane, nurbs, circle, bound)
            }
            SolvedCurveGeometry::Nurbs(edge_nurbs) => {
                plane_nurbs_is_nurbs(plane, nurbs, edge_nurbs, bound)
            }
            _ => false,
        };
    }
    match (image(surface, pcurve), curve) {
        (Some(Image::Line { direction }), SolvedCurveGeometry::Line(line)) => {
            direction.dot(*line.direction().as_raw()) > 0.0
        }
        (
            Some(Image::Circle {
                center,
                axis,
                radius,
            }),
            SolvedCurveGeometry::Circle(circle),
        ) => circle_matches(center, axis, radius, circle, bound),
        _ => false,
    }
}

fn circle_matches(
    center: Point3,
    axis: Vector3,
    radius: f64,
    circle: &CircleCurve,
    bound: f64,
) -> bool {
    let circle_axis = *circle.frame().axis().as_raw();
    let tilt = Vector3::new(
        axis.x - circle_axis.x,
        axis.y - circle_axis.y,
        axis.z - circle_axis.z,
    )
    .norm();
    let apart = center.distance(circle.center().get())
        + (radius - circle.radius().get()).abs()
        + radius * tilt;
    tilt < 1.0 && apart <= bound
}

fn image(surface: &SolvedSurfaceGeometry, pcurve: &PcurveGeometry) -> Option<Image> {
    match (surface, pcurve) {
        (SolvedSurfaceGeometry::Plane(plane), PcurveGeometry::Line(line)) => {
            let direction = line.direction().as_raw();
            let reference = plane.frame().reference().as_raw();
            let binormal = plane.frame().binormal();
            let binormal = binormal.as_raw();
            Some(Image::Line {
                direction: Vector3::new(
                    reference.x * direction.u + binormal.x * direction.v,
                    reference.y * direction.u + binormal.y * direction.v,
                    reference.z * direction.u + binormal.z * direction.v,
                ),
            })
        }
        (SolvedSurfaceGeometry::Plane(plane), PcurveGeometry::Circle(circle)) => {
            let [x, y] = [circle.x_axis().get(), circle.y_axis().get()];
            let chart = Transform2::affine([[x.u, y.u, 0.0], [x.v, y.v, 0.0]])?;
            let turn = chart.orientation()?;
            (chart.rigid_deviation() <= 2.0 * EPS_TOPOLOGY_READ_EXACT_GEOMETRY).then(|| {
                Image::Circle {
                    center: plane.point(circle.center().get()),
                    axis: plane.frame().axis().as_raw().scale(turn.signum()),
                    radius: circle.radius().get(),
                }
            })
        }
        (surface, PcurveGeometry::Line(line)) => {
            let (fixed, at, along) = constant_parameter(line)?;
            isoline_image(surface, fixed, at, along)
        }
        (surface, PcurveGeometry::Nurbs { nurbs }) => {
            let (fixed, at, along) = constant_nurbs_parameter(nurbs)?;
            isoline_image(surface, fixed, at, along)
        }
        _ => None,
    }
}

fn isoline_image(
    surface: &SolvedSurfaceGeometry,
    fixed: SurfaceParameterAxis,
    at: f64,
    along: f64,
) -> Option<Image> {
    match Isoline::of(surface, fixed, at)? {
        Isoline::Line { direction, .. } => Some(Image::Line {
            direction: direction.as_raw().scale(along.signum()),
        }),
        Isoline::Conic {
            center,
            frame,
            semiaxes: [first, second],
        } => (first == second).then(|| Image::Circle {
            center,
            axis: frame.axis().as_raw().scale(along.signum()),
            radius: first.abs(),
        }),
    }
}

fn constant_parameter(line: &LinePcurve) -> Option<(SurfaceParameterAxis, f64, f64)> {
    let origin: Point2 = line.origin().get();
    let direction = line.direction().as_raw();
    let is_zero =
        |part: f64, other: f64| part.abs() <= EPS_TOPOLOGY_READ_EXACT_GEOMETRY * other.abs();
    if is_zero(direction.u, direction.v) {
        Some((SurfaceParameterAxis::U, origin.u, direction.v))
    } else if is_zero(direction.v, direction.u) {
        Some((SurfaceParameterAxis::V, origin.v, direction.u))
    } else {
        None
    }
}

fn pcurve_bezier_spans(nurbs: &PcurveNurbs) -> Option<Vec<HomogeneousBezierSpan<3>>> {
    let degree = usize::try_from(nurbs.degree()).ok()?;
    if degree == 0 || degree > ALGEBRAIC_PROOF_DEGREE_LIMIT {
        return None;
    }
    let rows = nurbs.pole_rows();
    let count = rows.count();
    let mut controls = Vec::new();
    controls.try_reserve_exact(count).ok()?;
    for index in 0..count {
        let p = rows.point_at(index)?.get();
        let w = rows.weight_at(index).unwrap_or(1.0);
        if !w.is_finite() || w <= 0.0 {
            return None;
        }
        controls.push([p.u * w, p.v * w, w]);
    }
    homogeneous_spans(degree, nurbs.knots().as_slice(), &controls)
}

/// The Bernstein coefficients of the polynomial whose Bernstein forms of degree
/// `first` and `second` have the product coefficient `term(i, j)` for the pole
/// `i` of the one and the pole `j` of the other. `None` where a coefficient is
/// not finite.
fn product_coefficients(
    [first, second]: [usize; 2],
    term: impl Fn(usize, usize) -> Option<f64>,
) -> Option<Vec<f64>> {
    let degree = first.checked_add(second)?;
    let len = degree.checked_add(1_usize)?;
    let mut sums = Vec::new();
    sums.try_reserve_exact(len).ok()?;
    sums.extend((0..len).map(|_| 0.0_f64));
    for i in 0..=first {
        let factor = binomial(first, i)?;
        for j in 0..=second {
            let slot = sums.get_mut(i.checked_add(j)?)?;
            *slot += factor * binomial(second, j)? * term(i, j)?;
        }
    }
    sums.iter()
        .enumerate()
        .map(|(index, sum)| Some(sum / binomial(degree, index)?))
        .collect::<Option<Vec<_>>>()
        .filter(|coefficients| coefficients.iter().all(|value| value.is_finite()))
}

/// Checks whether a scalar rational Bezier curve `s(t) = sum(w_i * s_i * B_i^d) / sum(w_i * B_i^d)`
/// is monotonically non-decreasing (if `sign > 0`) or non-increasing (if `sign < 0`) over `[0, 1]`,
/// returning `Some(strictly_moved)` when valid.
fn rational_span_monotone(values: &[f64], weights: &[f64], sign: f64) -> Option<bool> {
    let d = values.len().checked_sub(1)?;
    if d == 0 || d > ALGEBRAIC_PROOF_DEGREE_LIMIT || weights.len() != values.len() {
        return None;
    }
    let scale = values.iter().fold(1.0_f64, |acc, &v| acc.max(v.abs()))
        * weights
            .iter()
            .fold(1.0_f64, |acc, &w| acc.max(w.abs()))
            .powi(2);
    let eps = EPS_TOPOLOGY_READ_EXACT_GEOMETRY * scale;
    let coefficients = product_coefficients([d, d.checked_sub(1_usize)?], |i, j| {
        let next = j.checked_add(1_usize)?;
        Some(
            *weights.get(i)?
                * (*weights.get(next)? * (*values.get(next)? - *values.get(i)?)
                    - *weights.get(j)? * (*values.get(j)? - *values.get(i)?)),
        )
    })?;
    if coefficients.iter().any(|&value| sign * value < -eps) {
        return None;
    }
    let moved = coefficients.iter().any(|&value| sign * value > eps);
    Some(moved)
}

fn constant_nurbs_parameter(nurbs: &PcurveNurbs) -> Option<(SurfaceParameterAxis, f64, f64)> {
    let rows = nurbs.pole_rows();
    let count = rows.count();
    if count < 2 {
        return None;
    }
    let first = rows.point_at(0)?.get();
    let (mut u_min, mut u_max) = (first.u, first.u);
    let (mut v_min, mut v_max) = (first.v, first.v);
    for i in 1..count {
        let p = rows.point_at(i)?.get();
        u_min = u_min.min(p.u);
        u_max = u_max.max(p.u);
        v_min = v_min.min(p.v);
        v_max = v_max.max(p.v);
    }
    let u_scale = u_min.abs().max(u_max.abs()).max(1.0);
    let v_scale = v_min.abs().max(v_max.abs()).max(1.0);
    let u_const = (u_max - u_min) <= EPS_TOPOLOGY_READ_EXACT_GEOMETRY * u_scale;
    let v_const = (v_max - v_min) <= EPS_TOPOLOGY_READ_EXACT_GEOMETRY * v_scale;
    let (fixed, at, free_axis) = match (u_const, v_const) {
        (true, false) => (SurfaceParameterAxis::U, u_min.midpoint(u_max), 1),
        (false, true) => (SurfaceParameterAxis::V, v_min.midpoint(v_max), 0),
        _ => return None,
    };
    let last = rows.point_at(count.checked_sub(1_usize)?)?.get();
    let delta = if free_axis == 1 {
        last.v - first.v
    } else {
        last.u - first.u
    };
    if !delta.is_finite() || delta.abs() <= EPS_TOPOLOGY_READ_EXACT_GEOMETRY {
        return None;
    }
    let sign = delta.signum();
    let spans = pcurve_bezier_spans(nurbs)?;
    let mut any_moved = false;
    for span in &spans {
        let mut vals = Vec::new();
        vals.try_reserve_exact(span.controls.len()).ok()?;
        let mut weights = Vec::new();
        weights.try_reserve_exact(span.controls.len()).ok()?;
        for c in &span.controls {
            let w = c[2];
            if !w.is_finite() || w <= 0.0 {
                return None;
            }
            vals.push(c[free_axis] / w);
            weights.push(w);
        }
        any_moved |= rational_span_monotone(&vals, &weights, sign)?;
    }
    any_moved.then_some((fixed, at, sign))
}

fn plane_nurbs_is_line(
    plane: &PlaneSurface,
    nurbs: &PcurveNurbs,
    line: &LineCurve,
    bound: f64,
) -> bool {
    let origin = line.origin().get();
    let dir = *line.direction().as_raw();
    let rows = nurbs.pole_rows();
    let count = rows.count();
    if count < 2 {
        return false;
    }
    for i in 0..count {
        let Some(p2) = rows.point_at(i).map(cadmpeg_ir::scalar::FinitePoint2::get) else {
            return false;
        };
        let p3 = plane.point(p2);
        let offset = Vector3::new(p3.x - origin.x, p3.y - origin.y, p3.z - origin.z);
        let proj = offset.dot(dir);
        let perp = Vector3::new(
            offset.x - dir.x * proj,
            offset.y - dir.y * proj,
            offset.z - dir.z * proj,
        )
        .norm();
        if !perp.is_finite() || perp > bound {
            return false;
        }
    }
    let Some(spans) = pcurve_bezier_spans(nurbs) else {
        return false;
    };
    let mut any_moved = false;
    for span in &spans {
        let mut vals = Vec::new();
        if vals.try_reserve_exact(span.controls.len()).is_err() {
            return false;
        }
        let mut weights = Vec::new();
        if weights.try_reserve_exact(span.controls.len()).is_err() {
            return false;
        }
        for c in &span.controls {
            let w = c[2];
            if !w.is_finite() || w <= 0.0 {
                return false;
            }
            let p3 = plane.point(Point2::new(c[0] / w, c[1] / w));
            let offset = Vector3::new(p3.x - origin.x, p3.y - origin.y, p3.z - origin.z);
            vals.push(offset.dot(dir));
            weights.push(w);
        }
        let Some(moved) = rational_span_monotone(&vals, &weights, 1.0) else {
            return false;
        };
        any_moved |= moved;
    }
    any_moved
}

fn plane_nurbs_is_circle(
    plane: &PlaneSurface,
    nurbs: &PcurveNurbs,
    circle: &CircleCurve,
    bound: f64,
) -> bool {
    let center = circle.center().get();
    let axis = *circle.frame().axis().as_raw();
    let ref_x = *circle.frame().reference().as_raw();
    let ref_y = *circle.frame().binormal().as_raw();
    let radius = circle.radius().get();
    let radius_sq = radius * radius;

    let rows = nurbs.pole_rows();
    let count = rows.count();
    if count < 2 {
        return false;
    }
    let mut max_z = 0.0_f64;
    for i in 0..count {
        let Some(p2) = rows.point_at(i).map(cadmpeg_ir::scalar::FinitePoint2::get) else {
            return false;
        };
        let p3 = plane.point(p2);
        let offset = Vector3::new(p3.x - center.x, p3.y - center.y, p3.z - center.z);
        let z = offset.dot(axis).abs();
        if !z.is_finite() || z > bound {
            return false;
        }
        max_z = max_z.max(z);
    }

    let Some(spans) = pcurve_bezier_spans(nurbs) else {
        return false;
    };
    let mut any_turned = false;
    for span in &spans {
        let d = match span.controls.len().checked_sub(1) {
            Some(d) if d > 0 && d <= ALGEBRAIC_PROOF_DEGREE_LIMIT => d,
            _ => return false,
        };
        let Some(cap) = d.checked_add(1_usize) else {
            return false;
        };
        let mut xs = Vec::new();
        if xs.try_reserve_exact(cap).is_err() {
            return false;
        }
        let mut ys = Vec::new();
        if ys.try_reserve_exact(cap).is_err() {
            return false;
        }
        let mut ws = Vec::new();
        if ws.try_reserve_exact(cap).is_err() {
            return false;
        }
        let mut w_min = f64::INFINITY;
        let mut w_max = 0.0_f64;
        for c in &span.controls {
            let w = c[2];
            if !w.is_finite() || w <= 0.0 {
                return false;
            }
            let p3 = plane.point(Point2::new(c[0] / w, c[1] / w));
            let offset = Vector3::new(p3.x - center.x, p3.y - center.y, p3.z - center.z);
            xs.push(offset.dot(ref_x));
            ys.push(offset.dot(ref_y));
            ws.push(w);
            w_min = w_min.min(w);
            w_max = w_max.max(w);
        }

        // Global radial error bound via exact degree-2d Bernstein polynomial
        // E(t) = X(t)^2 + Y(t)^2 - R^2 W(t)^2.
        let Some(radial) = product_coefficients([d, d], |i, j| {
            Some(
                *ws.get(i)?
                    * *ws.get(j)?
                    * (*xs.get(i)? * *xs.get(j)? + *ys.get(i)? * *ys.get(j)? - radius_sq),
            )
        }) else {
            return false;
        };
        let max_abs_e = radial
            .iter()
            .fold(0.0_f64, |largest, value| largest.max(value.abs()));
        let e_sq = max_abs_e / (w_min * w_min);
        if !e_sq.is_finite() || e_sq >= radius_sq {
            return false;
        }
        let radial_err = e_sq / (radius + (radius_sq - e_sq).sqrt());
        if !radial_err.is_finite() || radial_err.portable_hypot(max_z) > bound {
            return false;
        }

        // Global counterclockwise direction proof via exact degree-(2d-1)
        // Bernstein polynomial A(t) = X(t) Y'(t) - Y(t) X'(t).
        let Some(prev_d) = d.checked_sub(1_usize) else {
            return false;
        };
        let Some(turning) = product_coefficients([d, prev_d], |i, j| {
            let next = j.checked_add(1_usize)?;
            let cross_next = *xs.get(i)? * *ys.get(next)? - *ys.get(i)? * *xs.get(next)?;
            let cross_curr = *xs.get(i)? * *ys.get(j)? - *ys.get(i)? * *xs.get(j)?;
            Some(*ws.get(i)? * (*ws.get(next)? * cross_next - *ws.get(j)? * cross_curr))
        }) else {
            return false;
        };
        let ang_eps = EPS_TOPOLOGY_READ_EXACT_GEOMETRY * radius_sq * w_max * w_max;
        if turning.iter().any(|&value| value < -ang_eps) {
            return false;
        }
        any_turned |= turning.iter().any(|&value| value > ang_eps);
    }
    any_turned
}

fn plane_nurbs_is_nurbs(
    plane: &PlaneSurface,
    pcurve: &PcurveNurbs,
    edge_nurbs: &NurbsCurve,
    bound: f64,
) -> bool {
    let Ok(lifted) = pcurve.lift(|p| plane.point(p)) else {
        return false;
    };
    lifted.is_same_curve(
        edge_nurbs,
        Sense::Forward,
        ParameterRelation::Affine,
        EPS_TOPOLOGY_READ_EXACT_GEOMETRY,
        |left, right| left.distance(right) <= bound,
    )
}

fn nurbs_curve_is_line(curve: &NurbsCurve, line: &LineCurve, sign: f64, bound: f64) -> bool {
    let origin = line.origin().get();
    let dir = *line.direction().as_raw();
    let rows = curve.pole_rows();
    let count = curve.pole_count();
    if count < 2 {
        return false;
    }
    let degree = match usize::try_from(curve.degree()) {
        Ok(d) if d > 0 && d <= ALGEBRAIC_PROOF_DEGREE_LIMIT => d,
        _ => return false,
    };
    let mut controls = Vec::new();
    if controls.try_reserve_exact(count).is_err() {
        return false;
    }
    for i in 0..count {
        let Some(p) = rows.point_at(i).map(cadmpeg_ir::scalar::FinitePoint3::get) else {
            return false;
        };
        let w = rows.weight_at(i).unwrap_or(1.0);
        if !w.is_finite() || w <= 0.0 {
            return false;
        }
        let offset = Vector3::new(p.x - origin.x, p.y - origin.y, p.z - origin.z);
        let proj = offset.dot(dir);
        let perp = Vector3::new(
            offset.x - dir.x * proj,
            offset.y - dir.y * proj,
            offset.z - dir.z * proj,
        )
        .norm();
        if !perp.is_finite() || perp > bound {
            return false;
        }
        controls.push([proj * w, w]);
    }
    let Some(spans) = homogeneous_spans(degree, curve.knots().as_slice(), &controls) else {
        return false;
    };
    let mut any_moved = false;
    for span in &spans {
        let mut vals = Vec::new();
        if vals.try_reserve_exact(span.controls.len()).is_err() {
            return false;
        }
        let mut weights = Vec::new();
        if weights.try_reserve_exact(span.controls.len()).is_err() {
            return false;
        }
        for c in &span.controls {
            let w = c[1];
            if !w.is_finite() || w <= 0.0 {
                return false;
            }
            vals.push(c[0] / w);
            weights.push(w);
        }
        let Some(moved) = rational_span_monotone(&vals, &weights, sign) else {
            return false;
        };
        any_moved |= moved;
    }
    any_moved
}

fn is_nurbs_surface_isocurve(
    surface: &NurbsSurface,
    pcurve: &PcurveGeometry,
    pcurve_ends: [f64; 2],
    curve: &SolvedCurveGeometry,
    bound: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, ResourceLimit> {
    let (fixed, at, along, free_range) = match pcurve {
        PcurveGeometry::Line(line) => {
            let Some((fixed, at, along)) = constant_parameter(line) else {
                return Ok(false);
            };
            let origin = line.origin().get();
            let dir = line.direction().as_raw();
            let eval_free = |t: f64| match fixed {
                SurfaceParameterAxis::U => origin.v + dir.v * t,
                SurfaceParameterAxis::V => origin.u + dir.u * t,
            };
            let [a, b] = [eval_free(pcurve_ends[0]), eval_free(pcurve_ends[1])];
            (
                fixed,
                at,
                along,
                (a.is_finite() && b.is_finite()).then_some([a, b]),
            )
        }
        PcurveGeometry::Nurbs { nurbs } => {
            let Some((fixed, at, along)) = constant_nurbs_parameter(nurbs) else {
                return Ok(false);
            };
            let ends = nurbs.end_poles().map(|[s, e]| match fixed {
                SurfaceParameterAxis::U => [s.get().v, e.get().v],
                SurfaceParameterAxis::V => [s.get().u, e.get().u],
            });
            (fixed, at, along, ends)
        }
        _ => return Ok(false),
    };
    let Some(isoline) =
        nurbs_surface_isocurve(EvaluationAdmission::Decode(ctx), surface, fixed, at)?
    else {
        return Ok(false);
    };
    let sense = if along > 0.0 {
        Sense::Forward
    } else {
        Sense::Reversed
    };
    let matched = match curve {
        SolvedCurveGeometry::Nurbs(edge_nurbs) => {
            matches_curve_or_restriction(&isoline, free_range, |candidate| {
                candidate.is_same_curve(
                    edge_nurbs,
                    sense,
                    ParameterRelation::Affine,
                    EPS_TOPOLOGY_READ_EXACT_GEOMETRY,
                    |left, right| left.distance(right) <= bound,
                )
            })
        }
        SolvedCurveGeometry::Line(line) => {
            matches_curve_or_restriction(&isoline, free_range, |candidate| {
                nurbs_curve_is_line(candidate, line, along.signum(), bound)
            })
        }
        _ => false,
    };
    Ok(matched)
}

fn matches_curve_or_restriction(
    isoline: &NurbsCurve,
    free_range: Option<[f64; 2]>,
    mut check: impl FnMut(&NurbsCurve) -> bool,
) -> bool {
    if check(isoline) {
        return true;
    }
    let Some([a, b]) = free_range else {
        return false;
    };
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let slack = nurbs_domain_knots(
        isoline.degree(),
        isoline.knots().as_slice(),
        isoline.pole_count(),
    )
    .map_or(EPS_TOPOLOGY_READ_EXACT_GEOMETRY, |[d0, d1]| {
        EPS_TOPOLOGY_READ_EXACT_GEOMETRY * (d1 - d0).abs().max(1.0)
    });
    isoline
        .restricted([lo, hi], slack)
        .is_ok_and(|part| check(&part))
}

fn is_axis_revolution_circle(
    index: &ModelIndex<'_>,
    revolution: &cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction,
    pcurve: &PcurveGeometry,
    curve: &SolvedCurveGeometry,
    bound: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, ResourceLimit> {
    let SolvedCurveGeometry::Circle(circle) = curve else {
        return Ok(false);
    };
    let (fixed, at, along) = match pcurve {
        PcurveGeometry::Line(line) => match constant_parameter(line) {
            Some(parts) => parts,
            None => return Ok(false),
        },
        PcurveGeometry::Nurbs { nurbs } => match constant_nurbs_parameter(nurbs) {
            Some(parts) => parts,
            None => return Ok(false),
        },
        _ => return Ok(false),
    };
    if fixed != SurfaceParameterAxis::V {
        return Ok(false);
    }
    let Some(profile_point) = finite_or_refusal(model_curve_point_by_id(
        EvaluationAdmission::Decode(ctx),
        index,
        revolution.directrix(),
        at,
    ))?
    else {
        return Ok(false);
    };
    let p = profile_point.get();
    let axis_origin = revolution.axis_origin().get();
    let axis_dir = *revolution.axis_direction().as_raw();
    let rel = Vector3::new(
        p.x - axis_origin.x,
        p.y - axis_origin.y,
        p.z - axis_origin.z,
    );
    let height = rel.dot(axis_dir);
    let center = axis_origin.translated(axis_dir, height);
    let radius = center.distance(p);
    if !radius.is_finite() || radius <= 0.0 {
        return Ok(false);
    }
    Ok(circle_matches(
        center,
        axis_dir.scale(along.signum()),
        radius,
        circle,
        bound,
    ))
}

#[cfg(test)]
mod tests;
