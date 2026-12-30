// SPDX-License-Identifier: Apache-2.0
//! Conic branch admission from face-local spatial bounds.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::eval::edge_range::conic_angle_within;
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::UnitVector3;

use crate::families::standard::records::{StandardCurveSupport, StandardFaceBounds};

use super::{ANALYTIC_CURVE_ENDPOINT_TOLERANCE, STANDARD_FACE_BOUNDS_TOLERANCE};

const ARC_BOUND_SOURCE_ROUNDOFF_FACTOR: f64 = 3.0;

pub(super) fn source_roundoff(values: [f64; 3]) -> f64 {
    let scale = values
        .into_iter()
        .fold(1.0, |scale: f64, value| scale.max(value.abs()));
    ARC_BOUND_SOURCE_ROUNDOFF_FACTOR * f64::from(f32::EPSILON) * scale
}

pub(in crate::families::standard::decode) fn support_bounds(
    face_bounds: &[Option<StandardFaceBounds>],
    support: &StandardCurveSupport,
) -> [Option<StandardFaceBounds>; 2] {
    support
        .faces
        .map(|face| face_bounds.get(face).copied().flatten())
}

pub(in crate::families::standard::decode) fn bounded_circle_branch(
    center: Point3,
    radius: f64,
    axis: UnitVector3,
    endpoints: [Point3; 2],
    bounds: &[Option<StandardFaceBounds>; 2],
) -> Option<(UnitVector3, Vector3, [f64; 2])> {
    if bounds.iter().all(Option::is_none) {
        return None;
    }
    let mut candidates = [None, None];
    for (slot, axis) in [axis, axis.reversed()].into_iter().enumerate() {
        let reference = cadmpeg_ir::scalar::reference::derive_reference_direction(*axis.as_raw());
        let tangent = axis.as_raw().cross(reference);
        let circle = CircleCurve::try_new(center, *axis.as_raw(), reference, radius).ok()?;
        let circle = SolvedCurveGeometry::Circle(circle);
        let angle = |point| conic_angle_within(&circle, point, ANALYTIC_CURVE_ENDPOINT_TOLERANCE);
        let start = angle(endpoints[0])?;
        let sweep = f64::rem_euclid(angle(endpoints[1])? - start, std::f64::consts::TAU);
        if sweep <= 0.0 {
            continue;
        }
        let Some(range) = crate::nurbs::canonical_periodic_range([start, start + sweep]) else {
            continue;
        };
        let fits = branch_fits_bounds(
            center,
            reference.scale(radius),
            tangent.scale(radius),
            range,
            bounds,
        );
        if fits {
            candidates[slot] = Some((axis, reference, range));
        }
    }
    match candidates {
        [Some(candidate), None] | [None, Some(candidate)] => Some(candidate),
        _ => None,
    }
}

fn branch_fits_bounds(
    center: Point3,
    cosine: Vector3,
    sine: Vector3,
    range: [f64; 2],
    bounds: &[Option<StandardFaceBounds>; 2],
) -> bool {
    bounds
        .iter()
        .flatten()
        .all(|bounds| branch_bounds_gap(center, cosine, sine, range, bounds).1 == 0.0)
}

pub(in crate::families::standard::decode) fn branch_bounds_gaps(
    center: Point3,
    cosine: Vector3,
    sine: Vector3,
    range: [f64; 2],
    bounds: &[StandardFaceBounds],
) -> (f64, f64) {
    bounds
        .iter()
        .fold((0.0_f64, 0.0_f64), |(raw, admitted), bounds| {
            let (other_raw, other_admitted) =
                branch_bounds_gap(center, cosine, sine, range, bounds);
            (raw.max(other_raw), admitted.max(other_admitted))
        })
}

pub(in crate::families::standard::decode) fn branch_bounds_gap(
    center: Point3,
    cosine: Vector3,
    sine: Vector3,
    range: [f64; 2],
    bounds: &StandardFaceBounds,
) -> (f64, f64) {
    let center = [center.x, center.y, center.z];
    let cosine = [cosine.x, cosine.y, cosine.z];
    let sine = [sine.x, sine.y, sine.z];
    let mut raw_gap = 0.0_f64;
    let mut admitted_gap = 0.0_f64;
    for i in 0..3 {
        let point = |angle: f64| center[i] + cosine[i] * angle.cos() + sine[i] * angle.sin();
        let ends = [point(range[0]), point(range[1])];
        let mut lower = ends[0].min(ends[1]);
        let mut upper = ends[0].max(ends[1]);
        let phase = sine[i].atan2(cosine[i]);
        for extremum in [phase, phase + std::f64::consts::PI] {
            if f64::rem_euclid(extremum - range[0], std::f64::consts::TAU) <= range[1] - range[0] {
                let value = point(extremum);
                lower = lower.min(value);
                upper = upper.max(value);
            }
        }
        if !lower.is_finite() || !upper.is_finite() {
            return (f64::INFINITY, f64::INFINITY);
        }
        let scale = bounds.aabb_center[i]
            .get()
            .abs()
            .max(bounds.aabb_half_extents[i].get())
            .max(lower.abs())
            .max(upper.abs())
            .max(1.0);
        let allowance = STANDARD_FACE_BOUNDS_TOLERANCE
            .max(ARC_BOUND_SOURCE_ROUNDOFF_FACTOR * f64::from(f32::EPSILON) * scale);
        let gap = (bounds.aabb_center[i].get() - bounds.aabb_half_extents[i].get() - lower)
            .max(upper - bounds.aabb_center[i].get() - bounds.aabb_half_extents[i].get());
        raw_gap = raw_gap.max(gap);
        admitted_gap = admitted_gap.max(gap - allowance);
    }
    (raw_gap, admitted_gap)
}

pub(in crate::families::standard::decode) fn bounded_ellipse_branch(
    ellipse: cadmpeg_ir::geometry::analytic::EllipseCurve,
    endpoints: [Point3; 2],
    bounds: &[Option<StandardFaceBounds>; 2],
) -> Option<(cadmpeg_ir::geometry::analytic::EllipseCurve, [f64; 2])> {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    if bounds.iter().all(Option::is_none) || endpoints[0] == endpoints[1] {
        return None;
    }
    let mut candidates = [None, None];
    for (slot, reversed) in [false, true].into_iter().enumerate() {
        let mut candidate = ellipse;
        if reversed {
            candidate.reverse_parameterization();
        }
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(candidate));
        let start = super::standard_analytic_curve_angle(&geometry, endpoints[0])?;
        let end = super::standard_analytic_curve_angle(&geometry, endpoints[1])?;
        let sweep = f64::rem_euclid(end - start, std::f64::consts::TAU);
        if sweep <= 0.0 {
            continue;
        }
        let Some(range) = crate::nurbs::canonical_periodic_range([start, start + sweep]) else {
            continue;
        };
        let reference = *candidate.frame().reference().as_raw();
        let tangent = candidate.frame().axis().as_raw().cross(reference);
        if branch_fits_bounds(
            candidate.center().get(),
            reference.scale(candidate.major_radius().get()),
            tangent.scale(candidate.minor_radius().get()),
            range,
            bounds,
        ) {
            candidates[slot] = Some((candidate, range));
        }
    }
    match candidates {
        [Some(candidate), None] | [None, Some(candidate)] => Some(candidate),
        _ => None,
    }
}

#[cfg(test)]
mod tests;

/// Project `witness` radially onto `cylinder`, then axially onto the plane of `ellipse`.
pub(super) fn project_witness_to_cylinder_ellipse(
    witness: Point3,
    cylinder: &cadmpeg_ir::geometry::analytic::CylinderSurface,
    ellipse: &cadmpeg_ir::geometry::analytic::EllipseCurve,
    min_radial_norm: f64,
) -> Option<Point3> {
    let axis = *cylinder.frame().axis().as_raw();
    let normal = *ellipse.frame().axis().as_raw();
    let axis_dot_normal = axis.dot(normal);
    if !axis_dot_normal.is_finite()
        || axis_dot_normal.abs() <= super::CYLINDER_PLANE_CONIC_TOLERANCE
    {
        return None;
    }
    let origin = cylinder.origin().get();
    let offset = witness.vector_from(origin);
    let axial_part = axis.scale(offset.dot(axis));
    let radial = Vector3::new(
        offset.x - axial_part.x,
        offset.y - axial_part.y,
        offset.z - axial_part.z,
    );
    let norm = radial.norm();
    if !norm.is_finite() || norm <= min_radial_norm {
        return None;
    }
    let radial_point = origin.translated(radial.scale(cylinder.radius().get() / norm), 1.0);
    let axial = ellipse.center().get().vector_from(radial_point).dot(normal) / axis_dot_normal;
    if !axial.is_finite() {
        return None;
    }
    Some(radial_point.translated(axis, axial))
}

pub(in crate::families::standard::decode) fn witnessed_cylinder_ellipse_branch(
    ellipse: cadmpeg_ir::geometry::analytic::EllipseCurve,
    cylinder: &cadmpeg_ir::geometry::analytic::CylinderSurface,
    endpoints: [Point3; 2],
    witness: Point3,
    bounds: &[Option<StandardFaceBounds>; 2],
) -> Option<(cadmpeg_ir::geometry::analytic::EllipseCurve, [f64; 2], f64)> {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    let point = project_witness_to_cylinder_ellipse(witness, cylinder, &ellipse, 0.0)?;
    let mut geometry = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse));
    let range = super::standard_oriented_analytic_curve_parameter_range(
        &mut geometry,
        endpoints[0],
        endpoints[1],
        point,
    )?;
    let CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(selected)) = geometry else {
        return None;
    };
    let reference = *selected.frame().reference().as_raw();
    let tangent = selected.frame().axis().as_raw().cross(reference);
    if bounds.iter().all(Option::is_none) {
        return None;
    }
    let center = selected.center().get();
    let cosine = reference.scale(selected.major_radius().get());
    let sine = tangent.scale(selected.minor_radius().get());
    let complement = [range[1], range[0] + std::f64::consts::TAU];
    let mut inferred_gap = 0.0_f64;
    for bounds in bounds.iter().flatten() {
        let (gap, excess) = branch_bounds_gap(center, cosine, sine, range, bounds);
        if excess > 0.0 {
            let (other_gap, _) = branch_bounds_gap(center, cosine, sine, complement, bounds);
            if !gap.is_finite() || gap >= other_gap {
                return None;
            }
            inferred_gap = inferred_gap.max(gap);
        }
    }
    Some((selected, range, inferred_gap))
}
