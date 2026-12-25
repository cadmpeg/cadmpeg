// SPDX-License-Identifier: Apache-2.0
//! Charts of the exact helix surfaces.

use super::{
    admit_point, helix_differential, offset, vector_sum, EvaluationFailure, SurfaceJet,
    UNREACHED_POINT,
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
pub(super) fn path_frame(path: &HelixCurveConstruction, parameter: f64) -> (Vector3, Vector3) {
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

/// The point and partials of the linear helix surface
/// `S(u, t) = C(t) + u d(t)`. A `u` that is not finite, a `t` outside the
/// path angle interval, and a circular profile have no value.
pub(super) fn surface_jet(
    surface: &HelixSurfaceConstruction,
    u: f64,
    t: f64,
) -> Result<SurfaceJet, EvaluationFailure<Point3>> {
    let HelixSurfaceProfile::Line(line) = surface.profile() else {
        return Err(EvaluationFailure::NoValue);
    };
    let path = path_helix(surface).ok_or(EvaluationFailure::NoValue)?;
    let axis = path.axis().get().unit().ok_or(EvaluationFailure::NoValue)?;
    if !u.is_finite() {
        return Err(EvaluationFailure::NoValue);
    }
    let on_path =
        helix_differential(&path, t).map_err(|failure| failure.map(|_| UNREACHED_POINT))?;
    let direction = line.direction().get();
    let [across, turn] = line_profile(&path, direction, axis, t);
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
