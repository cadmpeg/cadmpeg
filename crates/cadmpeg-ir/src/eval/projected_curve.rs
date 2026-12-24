// SPDX-License-Identifier: Apache-2.0
//! Closest points on analytic supports and oriented planar offsets.

use super::admission::EvaluationAdmission;
use super::{
    admit_derivative, model_curve_differential_by_id_inner, model_curve_point_by_id_inner,
    scale_vector, EvaluationFailure, ModelCurveDifferential,
};
use crate::geometry::analytic::{CircleCurve, LineCurve};
use crate::geometry::curve_offsets::PlaneOffset;
use crate::geometry::curve_payloads::ProjectionCurvePayload;
use crate::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use crate::index::ModelIndex;
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};
use crate::units::{FinitePoint3, FiniteVector3};

pub(crate) fn project(surface: &SolvedSurfaceGeometry, point: Point3) -> Option<FinitePoint3> {
    let result = match surface {
        SolvedSurfaceGeometry::Plane(plane) => {
            let normal = *plane.frame().axis().as_raw();
            point.translated(normal, -point.vector_from(plane.origin().get()).dot(normal))
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let radial = point.vector_from(sphere.center().get());
            let direction = FiniteVector3::new(radial)?.unit_nonzero()?;
            sphere
                .center()
                .get()
                .translated(direction, sphere.radius().get().abs())
        }
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            let axis = *cylinder.frame().axis().as_raw();
            let delta = point.vector_from(cylinder.origin().get());
            let height = delta.dot(axis);
            let radial = delta - scale_vector(axis, height);
            let direction = FiniteVector3::new(radial)?.unit_nonzero()?;
            cylinder
                .origin()
                .get()
                .translated(axis, height)
                .translated(direction, cylinder.radius().get())
        }
        SolvedSurfaceGeometry::Cone(cone) if cone.ratio().get() == 1.0 => {
            let axis = *cone.frame().axis().as_raw();
            let delta = point.vector_from(cone.origin().get());
            let height = delta.dot(axis);
            let radial = delta - scale_vector(axis, height);
            let radius = radial.norm();
            let direction = FiniteVector3::new(radial)?.unit_nonzero()?;
            let slope = cone.half_angle().get().portable_tan();
            if slope != 0.0 && slope * (height + cone.radius().get() / slope) < 0.0 {
                return None;
            }
            let projected_height =
                (height + slope * (radius - cone.radius().get())) / (1.0 + slope * slope);
            let projected_radius = cone.radius().get() + slope * projected_height;
            if projected_radius <= 0.0 {
                return None;
            }
            cone.origin()
                .get()
                .translated(axis, projected_height)
                .translated(direction, projected_radius)
        }
        _ => return None,
    };
    FinitePoint3::new(result)
}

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

pub(super) fn projection_point(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    payload: &ProjectionCurvePayload,
    parameter: f64,
) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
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
    let point = model_curve_point_by_id_inner(admission, index, payload.source(), parameter)?;
    let solved = surface
        .geometry
        .solved()
        .ok_or(EvaluationFailure::NoValue)?;
    project(solved, point.get()).ok_or(EvaluationFailure::NoValue)
}

pub(super) fn offset_point(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    curve: PlaneOffset<'_>,
    parameter: f64,
) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
    offset_differential(admission, index, curve, parameter).map(|offset| offset.point)
}

/// The point of an offset and its tangent. The acceleration reads the third
/// derivative of the source, so it has no value.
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
