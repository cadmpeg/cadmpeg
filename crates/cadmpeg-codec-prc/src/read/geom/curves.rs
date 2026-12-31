// SPDX-License-Identifier: Apache-2.0
//! ISO 14739-1 exact curve (`12`–`26`) and math function (`902`–`912`) readers.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::bits::{BitError, BitReader};
use crate::model::common::prc_type;
use crate::model::geom::{Curve, IntersectionCrossing, MathFn1d, MathFn3d};

use super::super::common::read_domain;
use super::{read_content_curve, read_interval, read_param, read_tx_for_curve, surfaces, GeomCtx};

pub(super) fn read_ptr_curve(
    reader: &mut BitReader<'_>,
    gctx: &mut GeomCtx<'_, '_, '_>,
) -> Result<Option<u32>, BitError> {
    if reader.read_bool()? {
        let ref_id = reader.read_u32()?;
        let len = gctx.tables.curves.len();
        let valid = ref_id
            .checked_sub(1)
            .and_then(|i| usize::try_from(i).ok())
            .is_some_and(|i| i < len);
        if !valid {
            return Err(BitError::invalid(
                reader.bit_pos(),
                format!("curve back-reference {ref_id} out of range (len={len})"),
            ));
        }
        return Ok(Some(ref_id));
    }
    let tag_start = reader.bit_pos();
    let tag = reader.read_u32()?;
    if tag == prc_type::ROOT {
        return Ok(None);
    }
    let ref_id = gctx.reserve_curve_slot(tag_start)?;
    let curve = read_curve_body(reader, gctx, tag, tag_start)?;
    gctx.write_curve_slot(ref_id, curve);
    Ok(Some(ref_id))
}

fn read_curve_body(
    reader: &mut BitReader<'_>,
    gctx: &mut GeomCtx<'_, '_, '_>,
    tag: u32,
    tag_start: usize,
) -> Result<Curve, BitError> {
    gctx.enter(tag_start)?;
    let res = read_curve_body_inner(reader, gctx, tag, tag_start);
    gctx.leave();
    res
}

fn read_curve_body_inner(
    reader: &mut BitReader<'_>,
    gctx: &mut GeomCtx<'_, '_, '_>,
    tag: u32,
    tag_start: usize,
) -> Result<Curve, BitError> {
    let content = read_content_curve(reader, gctx.rctx)?;
    let is_3d = content.is_3d;

    if tag == prc_type::CRV_NURBS {
        let is_rational = reader.read_bool()?;
        let degree = reader.read_u32()?;
        let hi_cp = reader.read_u32()?;
        let hi_knot = reader.read_u32()?;
        let cp_count_u32 = hi_cp
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(tag_start, "CRV_NURBS pole count overflow"))?;
        let knot_count_u32 = hi_knot
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(tag_start, "CRV_NURBS knot count overflow"))?;
        let cp_count = usize::try_from(cp_count_u32)
            .map_err(|_| BitError::invalid(tag_start, "CRV_NURBS pole count overflow"))?;
        let knot_count = usize::try_from(knot_count_u32)
            .map_err(|_| BitError::invalid(tag_start, "CRV_NURBS knot count overflow"))?;
        let min_cp_bits = if is_3d { 3usize } else { 2usize };
        let cp_bits = cp_count
            .checked_mul(min_cp_bits)
            .ok_or_else(|| BitError::invalid(tag_start, "CRV_NURBS pole size overflow"))?;
        if cp_bits > reader.bits_left() || knot_count > reader.bits_left() {
            return Err(BitError::truncated(
                tag_start,
                format!("CRV_NURBS counts ({cp_count}, {knot_count}) exceed remaining bits"),
            ));
        }
        let mut control_points = gctx.rctx.alloc_vec(cp_count, "PRC NURBS curve pole")?;
        for _ in 0..cp_count {
            let x = reader.read_double()?;
            let y = reader.read_double()?;
            let z = if is_3d { reader.read_double()? } else { 0.0 };
            let w = if is_rational {
                reader.read_double()?
            } else {
                1.0
            };
            control_points.push([x, y, z, w]);
        }
        let mut knots = gctx.rctx.alloc_vec(knot_count, "PRC NURBS curve knot")?;
        for _ in 0..knot_count {
            knots.push(reader.read_double()?);
        }
        let knot_type = reader.read_u32()?;
        let curve_form = reader.read_u32()?;
        return Ok(Curve::Nurbs {
            content,
            is_rational,
            degree,
            control_points,
            knots,
            knot_type,
            curve_form,
        });
    }

    let transform = read_tx_for_curve(reader, is_3d)?;
    let param = read_param(reader)?;

    match tag {
        prc_type::CRV_LINE => Ok(Curve::Line {
            content,
            transform,
            param,
        }),
        prc_type::CRV_CIRCLE => Ok(Curve::Circle {
            content,
            transform,
            param,
            radius: reader.read_double()?,
        }),
        prc_type::CRV_ELLIPSE => Ok(Curve::Ellipse {
            content,
            transform,
            param,
            radius_at_x: reader.read_double()?,
            radius_at_y: reader.read_double()?,
        }),
        prc_type::CRV_PARABOLA => Ok(Curve::Parabola {
            content,
            transform,
            param,
            focal_length: reader.read_double()?,
            parametrization_type: reader.read_u8()?,
        }),
        prc_type::CRV_HYPERBOLA => {
            let semi_image_axis = reader.read_double()?;
            let semi_axis = reader.read_double()?;
            let parametrization_type = reader.read_u8()?;
            Ok(Curve::Hyperbola {
                content,
                transform,
                param,
                semi_axis,
                semi_image_axis,
                parametrization_type,
            })
        }
        prc_type::CRV_POLY_LINE => {
            let min_bits = if is_3d { 3 } else { 2 };
            let count = reader.read_length(min_bits)?;
            let mut points = gctx.rctx.alloc_vec(count, "PRC polyline point")?;
            for _ in 0..count {
                let p = if is_3d {
                    reader.read_vec3()?
                } else {
                    let q = reader.read_vec2()?;
                    [q[0], q[1], 0.0]
                };
                points.push(p);
            }
            Ok(Curve::PolyLine {
                content,
                transform,
                param,
                points,
            })
        }
        prc_type::CRV_COMPOSITE => {
            let count = reader.read_length(2)?;
            let mut curves = gctx.rctx.alloc_vec(count, "PRC composite subcurve")?;
            for _ in 0..count {
                let sc = read_ptr_curve(reader, gctx)?;
                let sense = reader.read_bool()?;
                curves.push((sc, sense));
            }
            let is_closed = reader.read_bool()?;
            Ok(Curve::Composite {
                content,
                transform,
                param,
                curves,
                is_closed,
            })
        }
        prc_type::CRV_ON_SURF => {
            let tolerance = reader.read_double()?;
            let curve_uv = read_ptr_curve(reader, gctx)?;
            let surface = surfaces::read_ptr_surface(reader, gctx)?;
            let uv_domain = read_domain(reader)?;
            Ok(Curve::OnSurf {
                content,
                transform,
                param,
                tolerance,
                curve_uv,
                surface,
                uv_domain,
            })
        }
        prc_type::CRV_OFFSET => {
            let base_curve = read_ptr_curve(reader, gctx)?;
            let offset_direction = reader.read_vec3()?;
            let offset_distance = reader.read_double()?;
            Ok(Curve::Offset {
                content,
                transform,
                param,
                base_curve,
                offset_direction,
                offset_distance,
            })
        }
        prc_type::CRV_HELIX => {
            let helix_type = reader.read_u8()?;
            let right_handed = reader.read_bool()?;
            let start = reader.read_vec3()?;
            match helix_type {
                0 => {
                    let ox = reader.read_double()?;
                    let dx = reader.read_double()?;
                    let oy = reader.read_double()?;
                    let dy = reader.read_double()?;
                    let oz = reader.read_double()?;
                    let dz = reader.read_double()?;
                    let pitch = reader.read_double()?;
                    let radius_evolution = reader.read_double()?;
                    Ok(Curve::HelixConst {
                        content,
                        transform,
                        param,
                        right_handed,
                        start,
                        origin: [ox, oy, oz],
                        direction: [dx, dy, dz],
                        pitch,
                        radius_evolution,
                    })
                }
                1 => {
                    let uz0 = reader.read_double()?;
                    let uu0 = reader.read_double()?;
                    let uz1 = reader.read_double()?;
                    let uu1 = reader.read_double()?;
                    let uz2 = reader.read_double()?;
                    let uu2 = reader.read_double()?;
                    let reserved = [
                        reader.read_double()?,
                        reader.read_double()?,
                        reader.read_double()?,
                        reader.read_double()?,
                    ];
                    let radius_law = read_math_1d(reader, gctx)?;
                    let z_law = read_math_1d(reader, gctx)?;
                    let theta_law = read_math_1d(reader, gctx)?;
                    Ok(Curve::HelixVariable {
                        content,
                        transform,
                        param,
                        right_handed,
                        start,
                        unit_z: [uz0, uz1, uz2],
                        unit_u: [uu0, uu1, uu2],
                        reserved,
                        radius_law,
                        z_law,
                        theta_law,
                    })
                }
                other => Err(BitError::invalid(
                    reader.bit_pos(),
                    format!("unknown CRV_Helix type {other}"),
                )),
            }
        }
        prc_type::CRV_INTERSECTION => {
            let surface_1 = surfaces::read_ptr_surface(reader, gctx)?;
            let surface_2 = surfaces::read_ptr_surface(reader, gctx)?;
            let sense_1 = reader.read_bool()?;
            let sense_2 = reader.read_bool()?;
            let sense_cross = reader.read_bool()?;
            let count = reader.read_length(20)?;
            let mut crossings = gctx.rctx.alloc_vec(count, "PRC intersection crossing")?;
            for _ in 0..count {
                crossings.push(IntersectionCrossing {
                    position: reader.read_vec3()?,
                    uv_1: reader.read_vec2()?,
                    uv_2: reader.read_vec2()?,
                    tangent: reader.read_vec3()?,
                    param: reader.read_double()?,
                    scale: reader.read_double()?,
                    flags: reader.read_u8()?,
                });
            }
            let start_limit = reader.read_vec3()?;
            let start_limit_type = reader.read_u32()?;
            let end_limit = reader.read_vec3()?;
            let end_limit_type = reader.read_u32()?;
            let chord_error = reader.read_double()?;
            let angle_error = reader.read_double()?;
            let param_respected = reader.read_bool()?;
            Ok(Curve::Intersection {
                content,
                transform,
                param,
                surface_1,
                surface_2,
                sense_1,
                sense_2,
                sense_cross,
                crossings,
                start_limit,
                start_limit_type,
                end_limit,
                end_limit_type,
                chord_error,
                angle_error,
                param_respected,
            })
        }
        prc_type::CRV_EQUATION => {
            let interval = read_interval(reader)?;
            let fx = read_math_1d(reader, gctx)?;
            let fy = read_math_1d(reader, gctx)?;
            let fz = if is_3d {
                Some(read_math_1d(reader, gctx)?)
            } else {
                None
            };
            Ok(Curve::Equation {
                content,
                transform,
                param,
                interval,
                fx,
                fy,
                fz,
            })
        }
        prc_type::CRV_TRANSFORM => {
            let base_curve = read_ptr_curve(reader, gctx)?;
            let math_fn = read_math_3d(reader, gctx)?;
            Ok(Curve::Transform {
                content,
                transform,
                param,
                base_curve,
                math_fn,
            })
        }
        prc_type::CRV_BLEND02_BOUNDARY => {
            let surface = surfaces::read_ptr_surface(reader, gctx)?;
            let bound = reader.read_i32()?;
            let count = reader.read_length(3)?;
            let mut crossing_points = gctx
                .rctx
                .alloc_vec(count, "PRC blend02 boundary crossing")?;
            for _ in 0..count {
                crossing_points.push(reader.read_vec3()?);
            }
            let chord_error = reader.read_double()?;
            let angle_error = reader.read_double()?;
            let bound_surface = surfaces::read_ptr_surface(reader, gctx)?;
            let sense_bound_surface = reader.read_bool()?;
            let intersection_order = reader.read_bool()?;
            let sense_intersection_order = reader.read_bool()?;
            let base_parameter = reader.read_double()?;
            let base_scale = reader.read_double()?;
            let start_limit_point = reader.read_vec3()?;
            let start_limit_type = reader.read_u32()?;
            let end_limit_point = reader.read_vec3()?;
            let end_limit_type = reader.read_u32()?;
            Ok(Curve::Blend02Boundary {
                content,
                transform,
                param,
                surface,
                bound,
                crossing_points,
                chord_error,
                angle_error,
                bound_surface,
                sense_bound_surface,
                intersection_order,
                sense_intersection_order,
                base_parameter,
                base_scale,
                start_limit_point,
                start_limit_type,
                end_limit_point,
                end_limit_type,
            })
        }
        other => Err(BitError::unsupported(
            tag_start,
            format!("unsupported curve type {other}"),
        )),
    }
}

pub(super) fn read_math_1d(
    reader: &mut BitReader<'_>,
    gctx: &mut GeomCtx<'_, '_, '_>,
) -> Result<MathFn1d, BitError> {
    let tag_start = reader.bit_pos();
    gctx.enter(tag_start)?;
    let res = (|| {
        let tag = reader.read_u32()?;
        match tag {
            prc_type::MATH_FCT_1D_POLYNOM => {
                let count = reader.read_length(1)?;
                let mut coefficients = gctx.rctx.alloc_vec(count, "PRC math1d coeff")?;
                for _ in 0..count {
                    coefficients.push(reader.read_double()?);
                }
                Ok(MathFn1d::Polynom { coefficients })
            }
            prc_type::MATH_FCT_1D_TRIGONOMETRIC => Ok(MathFn1d::Trigonometric {
                amplitude: reader.read_double()?,
                phi: reader.read_double()?,
                freq: reader.read_double()?,
                dc_offset: reader.read_double()?,
            }),
            prc_type::MATH_FCT_1D_FRACTION => {
                let numerator = Box::new(read_math_1d(reader, gctx)?);
                let denominator = Box::new(read_math_1d(reader, gctx)?);
                Ok(MathFn1d::Fraction {
                    numerator,
                    denominator,
                })
            }
            prc_type::MATH_FCT_1D_ARCTAN_COS => Ok(MathFn1d::ArctanCos {
                a: reader.read_double()?,
                b: reader.read_double()?,
                c: reader.read_double()?,
                d: reader.read_double()?,
                e: reader.read_double()?,
            }),
            prc_type::MATH_FCT_1D_COMBINATION => {
                let count = reader.read_length(2)?;
                let mut functions = gctx.rctx.alloc_vec(count, "PRC math1d term")?;
                for _ in 0..count {
                    let coeff = reader.read_double()?;
                    let func = read_math_1d(reader, gctx)?;
                    functions.push((coeff, func));
                }
                Ok(MathFn1d::Combination { functions })
            }
            other => Err(BitError::invalid(
                tag_start,
                format!("unknown MATH_FCT_1D tag {other}"),
            )),
        }
    })();
    gctx.leave();
    res
}

pub(super) fn read_math_3d(
    reader: &mut BitReader<'_>,
    gctx: &mut GeomCtx<'_, '_, '_>,
) -> Result<MathFn3d, BitError> {
    let tag_start = reader.bit_pos();
    gctx.enter(tag_start)?;
    let res = (|| {
        let tag = reader.read_u32()?;
        match tag {
            prc_type::ROOT => Ok(MathFn3d::Root),
            prc_type::MATH_FCT_3D_LINEAR => {
                let mut matrix = [0.0; 9];
                for slot in &mut matrix {
                    *slot = reader.read_double()?;
                }
                let translation = reader.read_vec3()?;
                Ok(MathFn3d::Linear {
                    matrix,
                    translation,
                })
            }
            prc_type::MATH_FCT_3D_NON_LINEAR => {
                let left = Box::new(read_math_3d(reader, gctx)?);
                let right = Box::new(read_math_3d(reader, gctx)?);
                let d2 = reader.read_double()?;
                let reserved_double = reader.read_double()?;
                let reserved_int = [reader.read_i32()?, reader.read_i32()?, reader.read_i32()?];
                Ok(MathFn3d::NonLinear {
                    left,
                    right,
                    d2,
                    reserved_double,
                    reserved_int,
                })
            }
            other => Err(BitError::invalid(
                tag_start,
                format!("unknown MATH_FCT_3D tag {other}"),
            )),
        }
    })();
    gctx.leave();
    res
}
