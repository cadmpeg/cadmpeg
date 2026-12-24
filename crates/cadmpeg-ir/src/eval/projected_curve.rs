// SPDX-License-Identifier: Apache-2.0
//! Points of projected curves and of oriented planar offsets.

use super::admission::EvaluationAdmission;
use super::{
    model_curve_differential_by_id_inner, model_curve_point_by_id_inner, EvaluationFailure,
};
use crate::geometry::analytic::Nappe;
use crate::geometry::curve_offsets::{CurveOffsetRange, OffsetSide};
use crate::geometry::curve_payloads::{OffsetCurveConstruction, ProjectionCurvePayload};
use crate::index::ModelIndex;
use crate::math::{Point3, Vector3};
use crate::units::{FinitePoint3, FiniteVector3};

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
    // Past the apex of a cone the nearest point is on the other nappe, and the
    // projection of a curve cannot change to it.
    if solved.nappe_at(point.get()) == Some(Nappe::Negative) {
        return Err(EvaluationFailure::NoValue);
    }
    solved
        .nearest_point(point.get())
        .ok_or(EvaluationFailure::NoValue)
}

pub(super) fn offset_point(
    admission: EvaluationAdmission<'_, '_>,
    index: &ModelIndex<'_>,
    payload: &OffsetCurveConstruction,
    parameter: f64,
) -> Result<FinitePoint3, EvaluationFailure<Point3>> {
    if matches!(payload.range(), Some(CurveOffsetRange::Variable { .. })) {
        return Err(EvaluationFailure::NoValue);
    }
    let OffsetSide::PlaneNormal { normal } = payload.side() else {
        return Err(EvaluationFailure::NoValue);
    };
    let source =
        model_curve_differential_by_id_inner(admission, index, payload.source(), parameter)?;
    offset(
        source.point.get(),
        source.tangent()?.get(),
        normal.get(),
        payload.distance().get(),
    )
    .ok_or(EvaluationFailure::NoValue)
}

#[cfg(test)]
mod tests;
