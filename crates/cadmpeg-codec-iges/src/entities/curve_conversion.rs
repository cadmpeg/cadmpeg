// SPDX-License-Identifier: Apache-2.0
//! Exact conversions from bounded analytic curves to NURBS carriers.

use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsError, NurbsPoles3};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::FinitePoint3;

const EPS_CURVE_CONVERSION_EXACT_GEOMETRY: f64 = 1.0e-12;

/// Angular slack this module allows when bounding or dividing a sweep.
pub(crate) const ANGULAR_TOLERANCE: f64 =
    std::f64::consts::TAU * EPS_CURVE_CONVERSION_EXACT_GEOMETRY;

pub(super) fn angularly_equal(left: f64, right: f64) -> bool {
    (left - right).abs() <= ANGULAR_TOLERANCE
}

/// The arc over an increasing angle `interval` of at most one turn, on knots
/// that are the angles.
pub(crate) fn turn_arc(interval: [f64; 2]) -> Option<RationalArc> {
    (interval[1] - interval[0] <= std::f64::consts::TAU + ANGULAR_TOLERANCE)
        .then(|| RationalArc::circular(interval, interval))
        .flatten()
}

pub(crate) fn circular_arc_nurbs(
    center: Point3,
    axis: Vector3,
    reference: Vector3,
    radius: PositiveLength,
    interval: [f64; 2],
) -> Result<Option<NurbsCurve>, NurbsError> {
    elliptical_arc_nurbs(center, axis, reference, radius, radius, interval)
}

pub(crate) fn elliptical_arc_nurbs(
    center: Point3,
    axis: Vector3,
    major_direction: Vector3,
    major_radius: PositiveLength,
    minor_radius: PositiveLength,
    interval: [f64; 2],
) -> Result<Option<NurbsCurve>, NurbsError> {
    let transverse = axis.cross(major_direction);
    turn_arc(interval)
        .map(|arc| {
            arc.curve(
                center,
                major_direction.scale(major_radius.get()),
                transverse.scale(minor_radius.get()),
            )
        })
        .transpose()
}

fn finite_arc_point(point: Point3) -> Result<FinitePoint3, NurbsError> {
    FinitePoint3::new(point)
        .ok_or_else(|| NurbsError::Structure("control_points contains a non-finite point".into()))
}

pub(crate) fn parabolic_arc_nurbs(
    vertex: Point3,
    axis: Vector3,
    major_direction: Vector3,
    focal_distance: PositiveLength,
    interval: [f64; 2],
) -> Result<Option<NurbsCurve>, NurbsError> {
    let [start, end] = interval;
    let delta = end - start;
    if !start.is_finite() || !end.is_finite() || start >= end {
        return Ok(None);
    }
    let half_delta = end * 0.5 - start * 0.5;
    let focal_distance = focal_distance.get();
    let transverse = axis.cross(major_direction);
    let product = |a, b| {
        cadmpeg_ir::math::product_quotient([focal_distance, a, b], [1.0])
            .map(cadmpeg_ir::scalar::FiniteReal::get)
    };
    let (
        Some(start_major),
        Some(start_minor),
        Some(middle_major),
        Some(middle_minor),
        Some(end_major),
        Some(end_minor),
    ) = (
        product(start, start),
        product(2.0, start),
        if delta.is_finite() {
            product(start, delta)
        } else {
            cadmpeg_ir::math::product_quotient([focal_distance, start, half_delta, 2.0], [1.0])
                .map(cadmpeg_ir::scalar::FiniteReal::get)
        },
        if delta.is_finite() {
            product(1.0, delta)
        } else {
            cadmpeg_ir::math::product_quotient([focal_distance, half_delta, 2.0], [1.0])
                .map(cadmpeg_ir::scalar::FiniteReal::get)
        },
        product(end, end),
        product(2.0, end),
    )
    else {
        return Ok(None);
    };
    let start_point = vertex
        .translated(major_direction, start_major)
        .translated(transverse, start_minor);
    let middle_point = start_point
        .translated(major_direction, middle_major)
        .translated(transverse, middle_minor);
    let end_point = vertex
        .translated(major_direction, end_major)
        .translated(transverse, end_minor);
    if ![start_point, middle_point, end_point]
        .iter()
        .all(Point3::is_finite)
    {
        return Ok(None);
    }
    let knots = vec![start, start, start, end, end, end];
    let mut points = Vec::new();
    for point in [start_point, middle_point, end_point] {
        points.push(finite_arc_point(point)?);
    }
    Ok(Some(NurbsCurve::new(
        2,
        knots,
        NurbsPoles3::Polynomial { points },
        false,
    )?))
}

#[cfg(test)]
mod tests;
