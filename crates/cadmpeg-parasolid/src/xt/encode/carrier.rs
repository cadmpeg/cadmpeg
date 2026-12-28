// SPDX-License-Identifier: Apache-2.0
//! Compact analytic carrier values.

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::math::{Point3, Vector3};

use super::construction::NoConeRecord;
use super::length::metres;

/// Give the fields that the record of an analytic surface states after its
/// sense to `push`, in their order. The sense of a sphere states the sign of
/// its radius. `false` for a surface without an analytic record.
pub(super) fn surface_fields(
    geometry: &SolvedSurfaceGeometry,
    reference: Vector3,
    length_scale: f64,
    mut push: impl FnMut(f64),
) -> bool {
    let scaled = |value: f64| metres(value, length_scale);
    let position = |point: Point3| <[f64; 3]>::from(point).map(scaled);
    let mut state = |fields: &[&[f64]]| {
        for value in fields.iter().copied().flatten() {
            push(*value);
        }
    };
    let reference = <[f64; 3]>::from(reference);
    match geometry {
        SolvedSurfaceGeometry::Plane(plane) => state(&[
            &position(plane.origin().get()),
            &<[f64; 3]>::from(*plane.frame().axis().as_raw()),
            &reference,
        ]),
        SolvedSurfaceGeometry::Cylinder(cylinder) => state(&[
            &position(cylinder.origin().get()),
            &<[f64; 3]>::from(*cylinder.frame().axis().as_raw()),
            &[scaled(cylinder.radius().get())],
            &reference,
        ]),
        SolvedSurfaceGeometry::Cone(cone) => state(&[
            &position(cone.origin().get()),
            &<[f64; 3]>::from(*cone.frame().axis().as_raw()),
            &[scaled(cone.radius().get())],
            &super::angle::cone_half_angle_fields(cone.half_angle().get()),
            &reference,
        ]),
        SolvedSurfaceGeometry::Sphere(sphere) => state(&[
            &position(sphere.center().get()),
            &[scaled(sphere.radius().get().abs())],
            &<[f64; 3]>::from(*sphere.frame().axis().as_raw()),
            &reference,
        ]),
        SolvedSurfaceGeometry::Torus(torus) => {
            let major = scaled(torus.major_radius().get());
            let major = if torus.parameter_frame_reversed() {
                -major
            } else {
                major
            };
            state(&[
                &position(torus.center().get()),
                &<[f64; 3]>::from(*torus.frame().axis().as_raw()),
                &[major, scaled(torus.minor_radius().get().abs())],
                &reference,
            ]);
        }
        SolvedSurfaceGeometry::Nurbs(_)
        | SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Transformed(_)
        | SolvedSurfaceGeometry::Unknown { .. } => return false,
    }
    true
}

/// The values of one compact analytic surface payload.
///
/// # Errors
///
/// Returns [`CodecError::NotImplemented`] for a surface that has no compact
/// record.
pub fn surface_values(
    geometry: &SurfaceGeometry,
    reference: Vector3,
    length_scale: f64,
    label: &str,
) -> Result<Vec<f64>, CodecError> {
    let refused = |text: &str| Err(CodecError::NotImplemented(format!("{label} {text}")));
    match geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone)) => {
            match NoConeRecord::of(cone) {
                Some(NoConeRecord::Elliptical) => {
                    return refused("compact cone carriers encode circular cones only");
                }
                Some(NoConeRecord::HalfAngle) => {
                    return refused("compact cone carriers require an acute positive half-angle");
                }
                None => {}
            }
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere))
            if sphere.radius().get() < 0.0 =>
        {
            // In-place patching overwrites trailing reals only and cannot flip the sense byte.
            return refused("compact sphere carriers require a positive radius");
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)) => {
            if !(torus.major_radius().get() > 0.0 && torus.minor_radius().get() > 0.0) {
                return refused("compact torus carriers require positive major and minor radii");
            }
        }
        _ => {}
    }
    let mut values = Vec::new();
    match geometry {
        SurfaceGeometry::Solved(solved)
            if surface_fields(solved, reference, length_scale, |value| values.push(value)) =>
        {
            Ok(values)
        }
        _ => Err(CodecError::NotImplemented(format!(
            "semantic {label} writer does not support this surface carrier"
        ))),
    }
}

/// Give the fields that the record of an analytic curve states after its sense
/// to `push`, in their order. `false` for a curve without an analytic record.
pub(super) fn curve_fields(
    geometry: &SolvedCurveGeometry,
    length_scale: f64,
    mut push: impl FnMut(f64),
) -> bool {
    let scaled = |value: f64| metres(value, length_scale);
    let position = |point: Point3| <[f64; 3]>::from(point).map(scaled);
    let mut state = |fields: &[&[f64]]| {
        for value in fields.iter().copied().flatten() {
            push(*value);
        }
    };
    match geometry {
        SolvedCurveGeometry::Line(line) => state(&[
            &position(line.origin().get()),
            &<[f64; 3]>::from(*line.direction().as_raw()),
        ]),
        SolvedCurveGeometry::Circle(circle) => state(&[
            &position(circle.center().get()),
            &<[f64; 3]>::from(*circle.frame().axis().as_raw()),
            &<[f64; 3]>::from(*circle.frame().reference().as_raw()),
            &[scaled(circle.radius().get())],
        ]),
        SolvedCurveGeometry::Ellipse(ellipse) => state(&[
            &position(ellipse.center().get()),
            &<[f64; 3]>::from(*ellipse.frame().axis().as_raw()),
            &<[f64; 3]>::from(*ellipse.frame().reference().as_raw()),
            &[
                scaled(ellipse.major_radius().get()),
                scaled(ellipse.minor_radius().get()),
            ],
        ]),
        SolvedCurveGeometry::Parabola(_)
        | SolvedCurveGeometry::Hyperbola(_)
        | SolvedCurveGeometry::Degenerate(_)
        | SolvedCurveGeometry::Composite { .. }
        | SolvedCurveGeometry::Nurbs(_)
        | SolvedCurveGeometry::Polyline(_)
        | SolvedCurveGeometry::Transformed(_)
        | SolvedCurveGeometry::Unknown { .. } => return false,
    }
    true
}

/// The values of one compact analytic curve payload.
///
/// # Errors
///
/// Returns [`CodecError::NotImplemented`] for a curve that has no compact
/// record.
pub fn curve_values(
    geometry: &CurveGeometry,
    length_scale: f64,
    label: &str,
) -> Result<Vec<f64>, CodecError> {
    let refusal = match geometry {
        CurveGeometry::Procedural { .. } => "does not support procedural curve carriers",
        CurveGeometry::Solved(solved) => {
            let mut values = Vec::new();
            if curve_fields(solved, length_scale, |value| values.push(value)) {
                return Ok(values);
            }
            match solved {
                SolvedCurveGeometry::Parabola(_) | SolvedCurveGeometry::Hyperbola(_) => {
                    "does not support parabola or hyperbola curves"
                }
                SolvedCurveGeometry::Degenerate(_) => "does not support degenerate curves",
                SolvedCurveGeometry::Composite { .. } => "does not support composite curves",
                SolvedCurveGeometry::Nurbs(_) => "does not support NURBS curves",
                SolvedCurveGeometry::Polyline(_) => "does not support polyline curve carriers",
                SolvedCurveGeometry::Transformed(_) => {
                    "does not support transformed curve carriers"
                }
                _ => "cannot regenerate an opaque curve",
            }
        }
    };
    Err(CodecError::NotImplemented(format!(
        "semantic {label} writer {refusal}"
    )))
}

/// The reference direction that the record of `geometry` states. A surface
/// without an analytic record states the x axis, which no writer reads.
pub fn surface_reference(geometry: &SolvedSurfaceGeometry) -> Vector3 {
    let frame = match geometry {
        SolvedSurfaceGeometry::Plane(plane) => plane.frame(),
        SolvedSurfaceGeometry::Cylinder(cylinder) => cylinder.frame(),
        SolvedSurfaceGeometry::Cone(cone) => cone.frame(),
        SolvedSurfaceGeometry::Sphere(sphere) => sphere.frame(),
        SolvedSurfaceGeometry::Torus(torus) => torus.frame(),
        SolvedSurfaceGeometry::Nurbs(_)
        | SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Transformed(_)
        | SolvedSurfaceGeometry::Unknown { .. } => return Vector3::new(1.0, 0.0, 0.0),
    };
    *frame.reference().as_raw()
}
