// SPDX-License-Identifier: Apache-2.0
//! Compact analytic carrier values.

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};

use super::construction::NoConeRecord;
use super::length::metres;

/// Writes one compact analytic surface payload: tag byte and big-endian values.
pub fn surface_values(
    geometry: &SurfaceGeometry,
    reference: cadmpeg_ir::math::Vector3,
    length_scale: f64,
    label: &str,
) -> Result<(u8, Vec<f64>), CodecError> {
    let scaled = |value: f64| metres(value, length_scale);
    let result = match geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) => {
            let origin = plane_surface.origin().get();
            let normal = plane_surface.frame().axis().as_raw();
            (
                0x32,
                vec![
                    scaled(origin.x),
                    scaled(origin.y),
                    scaled(origin.z),
                    normal.x,
                    normal.y,
                    normal.z,
                    reference.x,
                    reference.y,
                    reference.z,
                ],
            )
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) => {
            let origin = cylinder_surface.origin().get();
            let axis = cylinder_surface.frame().axis().as_raw();
            let radius = cylinder_surface.radius().get();
            (
                0x33,
                vec![
                    scaled(origin.x),
                    scaled(origin.y),
                    scaled(origin.z),
                    axis.x,
                    axis.y,
                    axis.z,
                    scaled(radius),
                    reference.x,
                    reference.y,
                    reference.z,
                ],
            )
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)) => {
            let origin = cone_surface.origin().get();
            let axis = cone_surface.frame().axis().as_raw();
            let radius = cone_surface.radius().get();
            let half_angle = cone_surface.half_angle().get();
            if let Some(reason) = NoConeRecord::of(cone_surface) {
                return Err(CodecError::NotImplemented(match reason {
                    NoConeRecord::Elliptical => {
                        format!("{label} compact cone carriers encode circular cones only")
                    }
                    NoConeRecord::HalfAngle => {
                        format!(
                            "{label} compact cone carriers require an acute positive half-angle"
                        )
                    }
                }));
            }
            let [sine, cosine] = super::angle::cone_half_angle_fields(half_angle);
            (
                0x34,
                vec![
                    scaled(origin.x),
                    scaled(origin.y),
                    scaled(origin.z),
                    axis.x,
                    axis.y,
                    axis.z,
                    scaled(radius),
                    sine,
                    cosine,
                    reference.x,
                    reference.y,
                    reference.z,
                ],
            )
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface)) => {
            let center = sphere_surface.center().get();
            let axis = sphere_surface.frame().axis().as_raw();
            let radius = sphere_surface.radius().get();
            if radius < 0.0 {
                return Err(CodecError::NotImplemented(format!(
                    "{label} compact sphere carriers require a positive radius"
                )));
            }
            let axis = *axis;
            (
                0x35,
                vec![
                    scaled(center.x),
                    scaled(center.y),
                    scaled(center.z),
                    scaled(radius),
                    axis.x,
                    axis.y,
                    axis.z,
                    reference.x,
                    reference.y,
                    reference.z,
                ],
            )
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)) => {
            let center = torus_surface.center().get();
            let axis = torus_surface.frame().axis().as_raw();
            let major_radius = torus_surface.major_radius().get();
            let minor_radius = torus_surface.minor_radius().get();
            if !(major_radius > minor_radius && minor_radius > 0.0) {
                return Err(CodecError::NotImplemented(format!(
                    "{label} compact torus carriers require major > minor > 0"
                )));
            }
            // A negative major radius states the reversed parameter frame.
            let stated_major = if torus_surface.parameter_frame_reversed() {
                -major_radius
            } else {
                major_radius
            };
            (
                0x36,
                vec![
                    scaled(center.x),
                    scaled(center.y),
                    scaled(center.z),
                    axis.x,
                    axis.y,
                    axis.z,
                    scaled(stated_major),
                    scaled(minor_radius),
                    reference.x,
                    reference.y,
                    reference.z,
                ],
            )
        }
        SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Nurbs(_)
            | SolvedSurfaceGeometry::Polygonal(_)
            | SolvedSurfaceGeometry::Transformed(_)
            | SolvedSurfaceGeometry::Unknown { .. },
        )
        | SurfaceGeometry::Procedural { .. } => {
            return Err(CodecError::NotImplemented(format!(
                "semantic {label} writer does not support this surface carrier"
            )))
        }
    };
    Ok(result)
}

/// Writes one compact analytic curve payload: tag byte and big-endian values.
pub fn curve_values(
    geometry: &CurveGeometry,
    length_scale: f64,
    label: &str,
) -> Result<(u8, Vec<f64>), CodecError> {
    let scaled = |value: f64| metres(value, length_scale);
    let result = match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) => {
            let origin = line_curve.origin().get();
            let direction = *line_curve.direction().as_raw();
            (
                0x1e,
                vec![
                    scaled(origin.x),
                    scaled(origin.y),
                    scaled(origin.z),
                    direction.x,
                    direction.y,
                    direction.z,
                ],
            )
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) => {
            let center = circle_curve.center().get();
            let axis = circle_curve.frame().axis().as_raw();
            let ref_direction = circle_curve.frame().reference().as_raw();
            let radius = circle_curve.radius().get();
            let reference = *ref_direction;
            (
                0x1f,
                vec![
                    scaled(center.x),
                    scaled(center.y),
                    scaled(center.z),
                    axis.x,
                    axis.y,
                    axis.z,
                    reference.x,
                    reference.y,
                    reference.z,
                    scaled(radius),
                ],
            )
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve)) => {
            let center = ellipse_curve.center().get();
            let axis = ellipse_curve.frame().axis().as_raw();
            let major_direction = ellipse_curve.frame().reference().as_raw();
            let major_radius = ellipse_curve.major_radius().get();
            let minor_radius = ellipse_curve.minor_radius().get();
            (
                0x20,
                vec![
                    scaled(center.x),
                    scaled(center.y),
                    scaled(center.z),
                    axis.x,
                    axis.y,
                    axis.z,
                    major_direction.x,
                    major_direction.y,
                    major_direction.z,
                    scaled(major_radius),
                    scaled(minor_radius),
                ],
            )
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Parabola(_)) => {
            return Err(CodecError::NotImplemented(format!(
                "semantic {label} writer does not support parabola or hyperbola curves"
            )))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(_)) => {
            return Err(CodecError::NotImplemented(format!(
                "semantic {label} writer does not support parabola or hyperbola curves"
            )))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(_)) => {
            return Err(CodecError::NotImplemented(format!(
                "semantic {label} writer does not support degenerate curves"
            )))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Composite { .. }) => {
            return Err(CodecError::NotImplemented(format!(
                "semantic {label} writer does not support composite curves"
            )))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_)) => {
            return Err(CodecError::NotImplemented(format!(
                "semantic {label} writer does not support NURBS curves"
            )))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Polyline(_)) => {
            return Err(CodecError::NotImplemented(format!(
                "semantic {label} writer does not support polyline curve carriers"
            )))
        }
        CurveGeometry::Procedural { .. } => {
            return Err(CodecError::NotImplemented(format!(
                "semantic {label} writer does not support procedural curve carriers"
            )))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Transformed(_)) => {
            return Err(CodecError::NotImplemented(format!(
                "semantic {label} writer does not support transformed curve carriers"
            )))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. }) => {
            return Err(CodecError::NotImplemented(format!(
                "semantic {label} writer cannot regenerate an opaque curve"
            )))
        }
    };
    Ok(result)
}

/// Reference direction the compact carrier record states for `geometry`.
///
/// A transformed carrier states the default direction and no basis is read.
/// Both callers pass the same carrier to `surface_values`, which refuses every
/// transformed surface, so a transformed carrier leaves the writer through
/// `CodecError::NotImplemented` and the direction stated here reaches no
/// record.
pub fn surface_reference(geometry: &SolvedSurfaceGeometry) -> cadmpeg_ir::math::Vector3 {
    const DEFAULT_REFERENCE: cadmpeg_ir::math::Vector3 = cadmpeg_ir::math::Vector3 {
        x: 1.0,
        y: 0.0,
        z: 0.0,
    };
    match geometry {
        SolvedSurfaceGeometry::Plane(plane_surface) => {
            let u_axis = plane_surface.frame().reference().as_raw();
            *u_axis
        }
        SolvedSurfaceGeometry::Cylinder(cylinder_surface) => {
            let ref_direction = cylinder_surface.frame().reference().as_raw();
            *ref_direction
        }
        SolvedSurfaceGeometry::Cone(cone_surface) => {
            let ref_direction = cone_surface.frame().reference().as_raw();
            *ref_direction
        }
        SolvedSurfaceGeometry::Torus(torus_surface) => {
            let ref_direction = torus_surface.frame().reference().as_raw();
            *ref_direction
        }
        SolvedSurfaceGeometry::Sphere(sphere_surface) => {
            let ref_direction = sphere_surface.frame().reference().as_raw();
            *ref_direction
        }
        SolvedSurfaceGeometry::Nurbs(_)
        | SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Transformed(_)
        | SolvedSurfaceGeometry::Unknown { .. } => DEFAULT_REFERENCE,
    }
}
