// SPDX-License-Identifier: Apache-2.0
//! Distance of display-mesh vertices from decoded surfaces, and the binary32
//! rounding of mesh coordinates.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point2, Point3};

/// Whether the distance of `point` from a surface with a closed form is at most
/// `allowance`. False where the distance is not known.
pub(crate) fn within(solved: &SolvedSurfaceGeometry, point: Point3, allowance: f64) -> bool {
    solved
        .signed_distance(point)
        .is_some_and(|distance| distance.abs() <= allowance)
}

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
    Ok(within(solved, point, allowance))
}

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
        None,
    )?;
    if let Some(found) = found {
        *parameters = Some(found.get());
    }
    Ok(found.is_some())
}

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
    let Some(exponent) = rounded
        .abs()
        .to_bits()
        .checked_shr(23)
        .and_then(|bits| u8::try_from(bits & 0xff).ok())
    else {
        return f64::INFINITY;
    };
    if exponent == 0 {
        f64::from(f32::from_bits(1))
    } else {
        let Some(unbiased) = i32::from(exponent)
            .checked_sub(127)
            .and_then(|value| value.checked_sub(23))
        else {
            return f64::INFINITY;
        };
        2.0_f64.powi(unbiased)
    }
}
