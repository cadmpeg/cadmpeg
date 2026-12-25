// SPDX-License-Identifier: Apache-2.0
//! Charts of the exact helix surfaces.

use super::{
    admit_point, helix_differential, offset, vector_sum, EvaluationFailure, ModelCurveDifferential,
    SurfaceJet, UNREACHED_POINT,
};
use crate::geometry::helix::{
    HelixCurveConstruction, HelixFrame, HelixSurfaceConstruction, HelixSurfaceProfile,
};
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};

/// The surface path as a helix curve over the surface's path angle interval.
pub(super) fn path_helix(surface: &HelixSurfaceConstruction) -> Option<HelixCurveConstruction> {
    let path = surface.path();
    let [first, second] = surface.dimension_range().get();
    HelixCurveConstruction::try_new(
        [first.min(second), first.max(second)],
        HelixFrame {
            center: *path.center().as_raw(),
            major: path.major().get(),
            minor: path.minor().get(),
            pitch: path.pitch().get(),
            axis: path.axis().get(),
        },
        path.apex_factor().get(),
        None,
    )
    .ok()
}

/// The radial vector `ρ(t)` and its derivative `τ(t)` of the path frame.
fn path_frame(path: &HelixCurveConstruction, parameter: f64) -> (Vector3, Vector3) {
    let (sine, cosine) = parameter.portable_sin_cos();
    let (major, minor) = (path.major().get(), path.minor().get());
    (
        vector_sum(&[(cosine, major), (sine, minor)]),
        vector_sum(&[(-sine, major), (cosine, minor)]),
    )
}

/// The displacement `d(t) = x ρ(t) + y τ(t) + z n` of the linear surface from
/// its path per unit of `u`, and `d'(t)`. `axis` is the unit axis `n`.
pub(super) fn line_profile(
    path: &HelixCurveConstruction,
    direction: Vector3,
    axis: Vector3,
    parameter: f64,
) -> [Vector3; 2] {
    let (radial, tangential) = path_frame(path, parameter);
    [
        vector_sum(&[
            (direction.x, radial),
            (direction.y, tangential),
            (direction.z, axis),
        ]),
        vector_sum(&[(direction.x, tangential), (-direction.y, radial)]),
    ]
}

/// The unit radial vector `ρ̂(t)` with its first and second derivatives, or
/// none where the radial vector vanishes.
pub(super) fn radial_unit(path: &HelixCurveConstruction, parameter: f64) -> Option<[Vector3; 3]> {
    let (radial, tangential) = path_frame(path, parameter);
    let length = radial.norm();
    if length == 0.0 {
        return None;
    }
    let outward = radial.scale(1.0 / length);
    // b = ρ·τ / |ρ|², the relative growth of |ρ|.
    let growth = radial.dot(tangential) / length / length;
    let turn = vector_sum(&[(1.0 / length, tangential), (-growth, outward)]);
    let speed = tangential.norm() / length;
    let growth_rate = speed * speed - 1.0 - 2.0 * growth * growth;
    let turn_rate = vector_sum(&[
        (-1.0 - growth_rate, outward),
        (-growth / length, tangential),
        (-growth, turn),
    ]);
    Some([outward, turn, turn_rate])
}

/// The point and partials of a helix surface: `S(u, t) = C(t) + u d(t)` for a
/// linear profile and `S(u, t) = C(t) + r (-cos u ρ̂(t) + sin u n)` for a
/// circular one. A `u` that is not finite, a `t` outside the path angle
/// interval, and a circular profile without a settled chart have no value.
pub(super) fn surface_jet(
    surface: &HelixSurfaceConstruction,
    u: f64,
    t: f64,
) -> Result<SurfaceJet, EvaluationFailure<Point3>> {
    if !u.is_finite() || !surface.chart_is_settled() {
        return Err(EvaluationFailure::NoValue);
    }
    let path = path_helix(surface).ok_or(EvaluationFailure::NoValue)?;
    let axis = path.axis().get().unit().ok_or(EvaluationFailure::NoValue)?;
    let on_path =
        helix_differential(&path, t).map_err(|failure| failure.map(|_| UNREACHED_POINT))?;
    match surface.profile() {
        HelixSurfaceProfile::Line(line) => {
            line_jet(on_path, &path, line.direction().get(), axis, u, t)
        }
        HelixSurfaceProfile::Circle(circle) => {
            circle_jet(on_path, &path, circle.radius().get(), axis, u, t)
        }
    }
}

/// The jet of the linear surface whose path stands at `on_path`.
fn line_jet(
    on_path: ModelCurveDifferential,
    path: &HelixCurveConstruction,
    direction: Vector3,
    axis: Vector3,
    u: f64,
    t: f64,
) -> Result<SurfaceJet, EvaluationFailure<Point3>> {
    let [across, turn] = line_profile(path, direction, axis, t);
    let point = admit_point(offset(on_path.point.get(), &[(u, across)]))?;
    // d''(t) = z n - d(t), since ρ'' = -ρ and τ'' = -τ.
    let turn_rate = vector_sum(&[(direction.z, axis), (-1.0, across)]);
    let first = on_path
        .tangent
        .map(|tangent| [across, vector_sum(&[(1.0, tangent.get()), (u, turn)])]);
    let second = on_path.acceleration.map(|acceleration| {
        [
            Vector3::new(0.0, 0.0, 0.0),
            turn,
            vector_sum(&[(1.0, acceleration.get()), (u, turn_rate)]),
        ]
    });
    Ok(SurfaceJet::formed(point, first, second))
}

/// The jet of the circular surface whose path stands at `on_path`.
fn circle_jet(
    on_path: ModelCurveDifferential,
    path: &HelixCurveConstruction,
    radius: f64,
    axis: Vector3,
    u: f64,
    t: f64,
) -> Result<SurfaceJet, EvaluationFailure<Point3>> {
    let [outward, turn, turn_rate] = radial_unit(path, t).ok_or(EvaluationFailure::NoValue)?;
    let (sine, cosine) = u.portable_sin_cos();
    let (along, across) = (radius * sine, radius * cosine);
    let point = admit_point(offset(
        on_path.point.get(),
        &[(-across, outward), (along, axis)],
    ))?;
    let around = vector_sum(&[(along, outward), (across, axis)]);
    let first = on_path
        .tangent
        .map(|tangent| [around, vector_sum(&[(1.0, tangent.get()), (-across, turn)])]);
    let second = on_path.acceleration.map(|acceleration| {
        [
            vector_sum(&[(across, outward), (-along, axis)]),
            vector_sum(&[(along, turn)]),
            vector_sum(&[(1.0, acceleration.get()), (-across, turn_rate)]),
        ]
    });
    Ok(SurfaceJet::formed(point, first, second))
}
