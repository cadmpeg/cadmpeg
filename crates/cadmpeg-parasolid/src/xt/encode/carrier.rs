// SPDX-License-Identifier: Apache-2.0
//! Compact carrier, NURBS, and value-array emission.

use std::num::NonZeroU16;

use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::units::FinitePoint3;

use super::construction::NoConeRecord;
use super::length::{metres, weighted_metres};
use super::record::{be16, be32, bef64, tag, take_attr};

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

/// Writes one NURBS surface wrapper, descriptor, and value arrays.
pub fn write_nurbs_surface(
    out: &mut Vec<u8>,
    wrapper: u16,
    nurbs: &NurbsSurface,
    next: &mut u16,
    length_scale: f64,
    entity: &str,
    label: &str,
) -> Result<(), CodecError> {
    let u_degree = u16::try_from(nurbs.u_degree()).map_err(|_| {
        CodecError::NotImplemented(format!(
            "{label} NURBS surface {entity} u degree exceeds the native u16 field"
        ))
    })?;
    let v_degree = u16::try_from(nurbs.v_degree()).map_err(|_| {
        CodecError::NotImplemented(format!(
            "{label} NURBS surface {entity} v degree exceeds the native u16 field"
        ))
    })?;
    if u_degree == 0 || v_degree == 0 {
        return Err(CodecError::Malformed(
            "NURBS surface degree must be positive".into(),
        ));
    }
    let u_count = u32::try_from(nurbs.u_count()).map_err(|_| {
        CodecError::NotImplemented(format!(
            "{label} NURBS surface {entity} u pole count exceeds the native u32 field"
        ))
    })?;
    let v_count = u32::try_from(nurbs.v_count()).map_err(|_| {
        CodecError::NotImplemented(format!(
            "{label} NURBS surface {entity} v pole count exceeds the native u32 field"
        ))
    })?;
    let u_unique = unique_knots(nurbs.u_knots(), entity, label)?;
    let v_unique = unique_knots(nurbs.v_knots(), entity, label)?;
    let poles = homogeneous_grid_poles(nurbs.pole_grid(), length_scale, label)?;
    let dimension = if nurbs.weights().is_some() { 4 } else { 3 };
    let u_knot_count = u32::try_from(u_unique.len()).map_err(|_| {
        CodecError::NotImplemented(format!(
            "{label} NURBS surface {entity} u distinct knot count exceeds the native u32 field"
        ))
    })?;
    let v_knot_count = u32::try_from(v_unique.len()).map_err(|_| {
        CodecError::NotImplemented(format!(
            "{label} NURBS surface {entity} v distinct knot count exceeds the native u32 field"
        ))
    })?;
    let descriptor = take_attr(next, label)?;
    let control = take_attr(next, label)?;
    let u_multiplicity = take_attr(next, label)?;
    let v_multiplicity = take_attr(next, label)?;
    let u_knots = take_attr(next, label)?;
    let v_knots = take_attr(next, label)?;
    tag(out, 0x7c);
    be16(out, wrapper);
    be32(out, 1);
    out.extend_from_slice(&[0; 10]);
    out.push(if nurbs.normal_reversed() { b'-' } else { b'+' });
    be16(out, descriptor);
    be16(out, 0);
    tag(out, 0x7e);
    be16(out, descriptor);
    // Descriptor `u_periodic` and `v_periodic`, the two logical bytes at +4
    // and +5 of the type-126 descriptor (`parasolid.md` §6.2).
    out.push(u8::from(nurbs.u_periodic()));
    out.push(u8::from(nurbs.v_periodic()));
    be16(out, u_degree);
    be16(out, v_degree);
    be32(out, u_count);
    be32(out, v_count);
    out.extend_from_slice(&[1, 1]);
    be32(out, u_knot_count);
    be32(out, v_knot_count);
    out.push(u8::from(nurbs.weights().is_some()));
    out.extend_from_slice(&[0, 0]);
    out.push(0x0c);
    be16(out, dimension);
    for attr in [control, u_multiplicity, v_multiplicity, u_knots, v_knots] {
        be16(out, attr);
    }
    f64_array(out, 0x2d, control, poles.into_iter(), entity, label)?;
    u16_array(
        out,
        u_multiplicity,
        u_unique.iter().map(|(_, multiplicity)| multiplicity.get()),
        entity,
        label,
    )?;
    u16_array(
        out,
        v_multiplicity,
        v_unique.iter().map(|(_, multiplicity)| multiplicity.get()),
        entity,
        label,
    )?;
    f64_array(
        out,
        0x80,
        u_knots,
        u_unique.iter().map(|(knot, _)| *knot),
        entity,
        label,
    )?;
    f64_array(
        out,
        0x80,
        v_knots,
        v_unique.iter().map(|(knot, _)| *knot),
        entity,
        label,
    )?;
    Ok(())
}

fn append_homogeneous_pole(
    out: &mut Vec<f64>,
    point: FinitePoint3,
    weight: Option<f64>,
    length_scale: f64,
    index: usize,
    label: &str,
) -> Result<(), CodecError> {
    let point = point.get();
    let homogeneous = [point.x, point.y, point.z].map(|value| match weight {
        Some(weight) => weighted_metres(value, weight, length_scale),
        None => metres(value, length_scale),
    });
    if !homogeneous.iter().all(|value| value.is_finite()) {
        return Err(CodecError::NotImplemented(format!(
            "{label} NURBS pole {index} scaled by its weight has no finite coordinate"
        )));
    }
    out.extend(homogeneous);
    if let Some(weight) = weight {
        out.push(weight);
    }
    Ok(())
}

fn homogeneous_grid_poles(
    poles: &NurbsPoleGrid<FinitePoint3>,
    length_scale: f64,
    label: &str,
) -> Result<Vec<f64>, CodecError> {
    let mut out = Vec::new();
    match poles {
        NurbsPoleGrid::Polynomial { rows } => {
            for (index, point) in rows.iter().flatten().enumerate() {
                append_homogeneous_pole(&mut out, *point, None, length_scale, index, label)?;
            }
        }
        NurbsPoleGrid::Rational { rows } => {
            for (index, pole) in rows.iter().flatten().enumerate() {
                append_homogeneous_pole(
                    &mut out,
                    pole.point,
                    Some(pole.weight.get()),
                    length_scale,
                    index,
                    label,
                )?;
            }
        }
    }
    Ok(out)
}

/// Collapses a knot vector into distinct values and their multiplicities.
pub(super) fn unique_knots(
    knots: &[f64],
    entity: &str,
    label: &str,
) -> Result<Vec<(f64, NonZeroU16)>, CodecError> {
    let mut out: Vec<(f64, NonZeroU16)> = Vec::new();
    for &knot in knots {
        if let Some((previous, multiplicity)) = out.last_mut() {
            if *previous == knot {
                *multiplicity = multiplicity.checked_add(1).ok_or_else(|| {
                    CodecError::NotImplemented(format!(
                        "{label} NURBS carrier {entity} knot multiplicity exceeds the native u16 field"
                    ))
                })?;
                continue;
            }
        }
        out.push((knot, NonZeroU16::MIN));
    }
    Ok(out)
}

/// The header of a counted value array of `kind` that holds `len` values.
fn array_header(
    out: &mut Vec<u8>,
    kind: u8,
    attr: u16,
    len: usize,
    entity: &str,
    label: &str,
) -> Result<(), CodecError> {
    let count = u32::try_from(len).map_err(|_| {
        CodecError::NotImplemented(format!(
            "{label} NURBS carrier {entity} array length exceeds the native u32 field"
        ))
    })?;
    tag(out, kind);
    out.push(0x2b);
    be32(out, count);
    be16(out, attr);
    Ok(())
}

fn f64_array(
    out: &mut Vec<u8>,
    kind: u8,
    attr: u16,
    values: impl ExactSizeIterator<Item = f64>,
    entity: &str,
    label: &str,
) -> Result<(), CodecError> {
    array_header(out, kind, attr, values.len(), entity, label)?;
    for value in values {
        bef64(out, value);
    }
    Ok(())
}

fn u16_array(
    out: &mut Vec<u8>,
    attr: u16,
    values: impl ExactSizeIterator<Item = u16>,
    entity: &str,
    label: &str,
) -> Result<(), CodecError> {
    array_header(out, 0x7f, attr, values.len(), entity, label)?;
    for value in values {
        be16(out, value);
    }
    Ok(())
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
