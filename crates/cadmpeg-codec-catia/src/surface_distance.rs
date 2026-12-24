// SPDX-License-Identifier: Apache-2.0
//! Distance of display-mesh vertices from decoded surfaces, and the binary32
//! rounding of mesh coordinates.

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point2, Point3};

use crate::surfacic_mesh::analytic_distance;

/// Whether `point` lies on `solved` within `allowance`. `parameters` are those
/// of [`on_nurbs_surface`].
pub(crate) fn on_surface(
    ctx: &DecodeContext<'_>,
    solved: &SolvedSurfaceGeometry,
    point: Point3,
    allowance: f64,
    parameters: &mut Option<Point2>,
) -> Result<bool, ResourceLimit> {
    if let SolvedSurfaceGeometry::Nurbs(nurbs) = solved {
        return on_nurbs_surface(ctx, nurbs, point, allowance, parameters);
    }
    Ok(analytic_distance(ctx, solved, point)?.is_some_and(|distance| distance <= allowance))
}

/// Whether `point` lies on `nurbs` within `allowance`.
///
/// `parameters` holds the surface parameters of the last point found. The
/// search starts there, because successive mesh vertices are neighbors, and
/// searches the complete surface when that start fails.
pub(crate) fn on_nurbs_surface(
    ctx: &DecodeContext<'_>,
    nurbs: &NurbsSurface,
    point: Point3,
    allowance: f64,
    parameters: &mut Option<Point2>,
) -> Result<bool, ResourceLimit> {
    let found = cadmpeg_ir::eval::nurbs_surface_parameter_within_tolerance(
        ctx,
        nurbs,
        point,
        *parameters,
        allowance,
    )?;
    if let Some(found) = found {
        *parameters = Some(found.get());
    }
    Ok(found.is_some())
}

/// The distance of `point` from an analytic surface, or `None` for another
/// surface kind or where the projection has no finite point.
pub(crate) fn solved_distance(
    ctx: &DecodeContext<'_>,
    solved: &SolvedSurfaceGeometry,
    point: Point3,
) -> Result<Option<f64>, ResourceLimit> {
    let Some(parameters) = cadmpeg_ir::eval::analytic_surface_parameters_solved(solved, point)
    else {
        return Ok(None);
    };
    let parameters = parameters.get();
    Ok(
        cadmpeg_ir::eval::finite_or_refusal(cadmpeg_ir::eval::decode::surface_point_solved(
            ctx,
            solved,
            parameters.u,
            parameters.v,
        ))?
        .map(|at| at.get().distance(point))
        .filter(|distance| distance.is_finite()),
    )
}

/// Whether the box of a mesh holds the box of stored vertices.
///
/// The stored vertices of a cylinder can sit on its generators while the mesh
/// spans the full circle, so the mesh box can be larger.
pub(crate) fn box_holds(mesh: [f64; 6], stored: [f64; 6], sag: f64) -> bool {
    let slack = |axis: usize| sag + binary32_spacing(mesh[axis]) + binary32_spacing(stored[axis]);
    (0..3).all(|axis| mesh[axis] <= stored[axis] + slack(axis))
        && (3..6).all(|axis| mesh[axis] + slack(axis) >= stored[axis])
}

pub(crate) fn point_box(points: &[Point3]) -> Option<[f64; 6]> {
    let first = points.first()?;
    let mut boxed = [first.x, first.y, first.z, first.x, first.y, first.z];
    for point in points.iter().skip(1) {
        boxed[0] = boxed[0].min(point.x);
        boxed[1] = boxed[1].min(point.y);
        boxed[2] = boxed[2].min(point.z);
        boxed[3] = boxed[3].max(point.x);
        boxed[4] = boxed[4].max(point.y);
        boxed[5] = boxed[5].max(point.z);
    }
    Some(boxed)
}

/// The box of the poles, which holds a surface whose weights are positive.
pub(crate) fn pole_box(surface: &NurbsSurface) -> Option<[f64; 6]> {
    let positive = surface
        .pole_weights()
        .is_none_or(|weights| weights.iter().all(|weight| weight.get() > 0.0));
    let poles: Vec<Point3> = surface
        .poles()
        .into_iter()
        .map(cadmpeg_ir::units::FinitePoint3::get)
        .collect();
    positive.then(|| point_box(&poles)).flatten()
}

/// Whether a surface inside `bounds` can pass within `reach` of `point`. The
/// margin covers the rounding of an evaluated surface point.
pub(crate) fn box_reaches(bounds: [f64; 6], point: Point3, reach: f64) -> bool {
    let widest = bounds
        .iter()
        .fold(0.0_f64, |most, value| most.max(value.abs()));
    let reach = reach + vertex_rounding(point) + widest * f64::EPSILON.sqrt();
    [point.x, point.y, point.z]
        .into_iter()
        .enumerate()
        .all(|(axis, value)| value >= bounds[axis] - reach && value <= bounds[axis + 3] + reach)
}

/// The Euclidean length of the binary32 spacings of three coordinates.
pub(crate) fn vertex_rounding(point: Point3) -> f64 {
    let x = binary32_spacing(point.x);
    let y = binary32_spacing(point.y);
    let z = binary32_spacing(point.z);
    (x * x + y * y + z * z).sqrt()
}

pub(crate) fn binary32_spacing(value: f64) -> f64 {
    let Some(rounded) = cadmpeg_core::convert::f32_from_f64(value) else {
        return f64::INFINITY;
    };
    let Ok(exponent) = u8::try_from((rounded.abs().to_bits() >> 23) & 0xff) else {
        return f64::INFINITY;
    };
    if exponent == 0 {
        f64::from(f32::from_bits(1))
    } else {
        let unbiased = i32::from(exponent) - 127 - 23;
        2.0_f64.powi(unbiased)
    }
}
