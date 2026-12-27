// SPDX-License-Identifier: Apache-2.0
//! Points of projected curves and of oriented planar offsets.

use super::admission::EvaluationAdmission;
use super::{
    admit_derivative, model_curve_differential_by_id_inner, model_curve_point_by_id_inner,
    EvaluationFailure, ModelCurveDifferential,
};
use crate::geometry::analytic::{CircleCurve, LineCurve, Nappe};
use crate::geometry::curve_offsets::PlaneOffset;
use crate::geometry::curve_payloads::ProjectionCurvePayload;
use crate::geometry::SolvedCurveGeometry;
use crate::index::ModelIndex;
use crate::math::{Point3, Vector3};
use crate::units::{FinitePoint3, FiniteVector3};

/// The largest sine of the angle between the normal of an offset and the axis
/// of a circle that it offsets as a circle. The two directions can come from
/// different records, each with its own rounding.
const EPS_OFFSET_CIRCLE_AXIS: f64 = 1.0e-9;

impl PlaneOffset<'_> {
    /// The offset of a solved source as a curve of the same kind and
    /// parameterization: a line, or a circle about the normal. An offset by
    /// zero is its source.
    #[must_use]
    pub fn solve(&self, source: &SolvedCurveGeometry) -> Option<SolvedCurveGeometry> {
        match source {
            _ if self.distance == 0.0 => Some(source.clone()),
            SolvedCurveGeometry::Line(line) => {
                let direction = line.direction();
                let origin = offset(
                    line.origin().get(),
                    *direction.as_raw(),
                    self.normal,
                    self.distance,
                )?;
                Some(SolvedCurveGeometry::Line(LineCurve::new(origin, direction)))
            }
            SolvedCurveGeometry::Circle(circle) => {
                let axis = *circle.frame().axis().as_raw();
                if self.normal.cross(axis).norm() > EPS_OFFSET_CIRCLE_AXIS {
                    return None;
                }
                let inward = self.distance * self.normal.dot(axis).signum();
                CircleCurve::try_new(
                    circle.center().get(),
                    axis,
                    *circle.frame().reference().as_raw(),
                    circle.radius().get() - inward,
                )
                .ok()
                .map(SolvedCurveGeometry::Circle)
            }
            _ => None,
        }
    }
}

pub(crate) fn offset(
    point: Point3,
    tangent: Vector3,
    normal: Vector3,
    distance: f64,
) -> Option<FinitePoint3> {
    let tangent = FiniteVector3::new(tangent)?.unit_nonzero()?;
    let side = FiniteVector3::new(normal.cross(tangent))?.unit_nonzero()?;
    FinitePoint3::new(point.translated(side, distance))
}

fn projection_support_surface<'ir>(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'ir>,
    payload: &ProjectionCurvePayload,
) -> Result<&'ir crate::geometry::SolvedSurfaceGeometry, EvaluationFailure<Point3>> {
    let mut supports = payload
        .context()
        .sides()
        .iter()
        .filter_map(|side| side.surface.as_ref());
    let support = supports.next().ok_or(EvaluationFailure::NoValue)?;
    if supports.next().is_some() {
        return Err(EvaluationFailure::NoValue);
    }
    let surface = index
        .surfaces(support.as_str(), admission)
        .map_err(EvaluationFailure::from)?
        .ok_or(EvaluationFailure::NoValue)?;
    surface.geometry.solved().ok_or(EvaluationFailure::NoValue)
}

pub(super) fn projection_point(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    payload: &ProjectionCurvePayload,
    parameter: f64,
) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
    let solved = projection_support_surface(admission, index, payload)?;
    let point = model_curve_point_by_id_inner(admission, index, payload.source(), parameter)?;
    if solved.nappe_at(point.get()) == Some(Nappe::Negative) {
        return Err(EvaluationFailure::NoValue);
    }
    solved
        .nearest_point(point.get())
        .ok_or(EvaluationFailure::NoValue)
}

pub(super) fn projection_differential(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    payload: &ProjectionCurvePayload,
    parameter: f64,
) -> Result<ModelCurveDifferential, EvaluationFailure<Point3>> {
    let solved = projection_support_surface(admission, index, payload)?;
    let source =
        model_curve_differential_by_id_inner(admission, index, payload.source(), parameter)?;
    if solved.nappe_at(source.point.get()) == Some(Nappe::Negative) {
        return Err(EvaluationFailure::NoValue);
    }
    let point = solved
        .nearest_point(source.point.get())
        .ok_or(EvaluationFailure::NoValue)?;
    if let crate::geometry::SolvedSurfaceGeometry::Plane(plane) = solved {
        let normal = *plane.frame().axis().as_raw();
        let project = |vector: Vector3| vector - normal.scale(vector.dot(normal));
        return Ok(ModelCurveDifferential {
            point,
            tangent: source
                .tangent
                .and_then(|tangent| admit_derivative(project(tangent.get()))),
            acceleration: source
                .acceleration
                .and_then(|acceleration| admit_derivative(project(acceleration.get()))),
        });
    }
    let tangent = source.tangent.and_then(|tangent| {
        let uv = super::analytic_surface_parameters_solved(solved, point.get())
            .ok_or(EvaluationFailure::NoValue)?;
        let jet = super::surface_second_partials(admission, solved, uv.u, uv.v)
            .map_err(|failure| failure.map(|_| ()))?;
        let d = source.point.get().vector_from(point.get());
        let (su, sv) = (jet.du.get(), jet.dv.get());
        let a00 = su.dot(su) - d.dot(jet.duu.get());
        let a01 = su.dot(sv) - d.dot(jet.duv.get());
        let a11 = sv.dot(sv) - d.dot(jet.dvv.get());
        let det = a00 * a11 - a01 * a01;
        if !det.is_finite() || det.abs() <= 1.0e-18 {
            return Err(EvaluationFailure::NoValue);
        }
        let b0 = tangent.get().dot(su);
        let b1 = tangent.get().dot(sv);
        let du = (a11 * b0 - a01 * b1) / det;
        let dv = (a00 * b1 - a01 * b0) / det;
        admit_derivative(su.scale(du) + sv.scale(dv))
    });
    Ok(ModelCurveDifferential {
        point,
        tangent,
        acceleration: Err(EvaluationFailure::NoValue),
    })
}

pub(super) fn offset_point(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    curve: PlaneOffset<'_>,
    parameter: f64,
) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
    offset_differential(admission, index, curve, parameter).map(|offset| offset.point)
}

pub(super) fn offset_differential(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    curve: PlaneOffset<'_>,
    parameter: f64,
) -> Result<ModelCurveDifferential, EvaluationFailure<Point3>> {
    let source = model_curve_differential_by_id_inner(admission, index, curve.source, parameter)?;
    if curve.distance == 0.0 {
        return Ok(source);
    }
    let first = source.tangent()?.get();
    let point = offset(source.point.get(), first, curve.normal, curve.distance)
        .ok_or(EvaluationFailure::NoValue)?;
    // The side is `u = (V x C') / |V x C'|`, so `u'` is the part of
    // `(V x C") / |V x C'|` that is perpendicular to `u`.
    let tangent = source.acceleration.and_then(|second| {
        let across = curve.normal.cross(first);
        let speed = across.norm();
        let side = across.scale(1.0 / speed);
        let turn = curve.normal.cross(second.get());
        let turn = (turn - side.scale(turn.dot(side))).scale(1.0 / speed);
        admit_derivative(first + turn.scale(curve.distance))
    });
    Ok(ModelCurveDifferential {
        point,
        tangent,
        acceleration: Err(EvaluationFailure::NoValue),
    })
}

#[cfg(test)]
mod tests;
