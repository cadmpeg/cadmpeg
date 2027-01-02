// SPDX-License-Identifier: Apache-2.0
//! ISO 14739-1 exact surface (`77`–`94`) readers.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::bits::{BitError, BitReader};
use crate::model::common::{prc_type, SurfacePlane};
use crate::model::geom::{Blend03Station, Surface};

use super::super::common::{read_domain, read_transform_3d};
use super::{curves, read_content_surface_hdr, read_uv_param, GeomCtx};

/// Reads one tagged surface record that is stored inline without a table slot.
pub(super) fn read_surface_for_geomz(
    reader: &mut BitReader<'_>,
    gctx: &mut GeomCtx<'_, '_, '_>,
) -> Result<Surface, BitError> {
    let tag_start = reader.bit_pos();
    let tag = reader.read_u32()?;
    read_surface_body(reader, gctx, tag, tag_start)
}

pub(super) fn read_ptr_surface(
    reader: &mut BitReader<'_>,
    gctx: &mut GeomCtx<'_, '_, '_>,
) -> Result<Option<u32>, BitError> {
    if reader.read_bool()? {
        let ref_id = reader.read_u32()?;
        let len = gctx.tables.surfaces.len();
        let valid = ref_id
            .checked_sub(1)
            .and_then(|i| usize::try_from(i).ok())
            .is_some_and(|i| i < len);
        if !valid {
            return Err(BitError::invalid(
                reader.bit_pos(),
                format!("surface back-reference {ref_id} out of range (len={len})"),
            ));
        }
        return Ok(Some(ref_id));
    }
    let tag_start = reader.bit_pos();
    let tag = reader.read_u32()?;
    if tag == prc_type::ROOT {
        return Ok(None);
    }
    let ref_id = gctx.reserve_surface_slot(tag_start)?;
    let surf = read_surface_body(reader, gctx, tag, tag_start)?;
    gctx.write_surface_slot(ref_id, surf);
    Ok(Some(ref_id))
}

fn read_surface_body(
    reader: &mut BitReader<'_>,
    gctx: &mut GeomCtx<'_, '_, '_>,
    tag: u32,
    tag_start: usize,
) -> Result<Surface, BitError> {
    gctx.enter(tag_start)?;
    let res = read_surface_body_inner(reader, gctx, tag, tag_start);
    gctx.leave();
    res
}

fn read_surface_body_inner(
    reader: &mut BitReader<'_>,
    gctx: &mut GeomCtx<'_, '_, '_>,
    tag: u32,
    tag_start: usize,
) -> Result<Surface, BitError> {
    if tag == prc_type::SURF_BLEND04 {
        return Err(BitError::unsupported(
            tag_start,
            "SURF_Blend04 (94) layout is not implemented",
        ));
    }
    let content = read_content_surface_hdr(reader, gctx.rctx)?;

    if tag == prc_type::SURF_NURBS {
        let is_rational = reader.read_bool()?;
        let degree_u = reader.read_u32()?;
        let degree_v = reader.read_u32()?;
        let hi_u = reader.read_u32()?;
        let hi_v = reader.read_u32()?;
        let hi_ku = reader.read_u32()?;
        let hi_kv = reader.read_u32()?;
        let count_u_u32 = hi_u
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(tag_start, "SURF_NURBS U count overflow"))?;
        let count_v_u32 = hi_v
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(tag_start, "SURF_NURBS V count overflow"))?;
        let count_ku_u32 = hi_ku
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(tag_start, "SURF_NURBS U knot count overflow"))?;
        let count_kv_u32 = hi_kv
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(tag_start, "SURF_NURBS V knot count overflow"))?;
        let count_u = usize::try_from(count_u_u32)
            .map_err(|_| BitError::invalid(tag_start, "SURF_NURBS U count overflow"))?;
        let count_v = usize::try_from(count_v_u32)
            .map_err(|_| BitError::invalid(tag_start, "SURF_NURBS V count overflow"))?;
        let count_ku = usize::try_from(count_ku_u32)
            .map_err(|_| BitError::invalid(tag_start, "SURF_NURBS U knot count overflow"))?;
        let count_kv = usize::try_from(count_kv_u32)
            .map_err(|_| BitError::invalid(tag_start, "SURF_NURBS V knot count overflow"))?;
        let cp_count = count_u
            .checked_mul(count_v)
            .ok_or_else(|| BitError::invalid(tag_start, "SURF_NURBS pole grid overflow"))?;
        let min_cp_bits = cp_count
            .checked_mul(3)
            .ok_or_else(|| BitError::invalid(tag_start, "SURF_NURBS pole bits overflow"))?;
        if min_cp_bits > reader.bits_left()
            || count_ku > reader.bits_left()
            || count_kv > reader.bits_left()
        {
            return Err(BitError::truncated(
                tag_start,
                format!("SURF_NURBS counts ({count_u}x{count_v}, {count_ku}, {count_kv}) exceed remaining bits"),
            ));
        }
        let mut control_points = gctx.rctx.alloc_vec(cp_count, "PRC NURBS surface pole")?;
        for _ in 0..cp_count {
            let x = reader.read_double()?;
            let y = reader.read_double()?;
            let z = reader.read_double()?;
            let w = if is_rational {
                reader.read_double()?
            } else {
                1.0
            };
            control_points.push([x, y, z, w]);
        }
        let mut knots_u = gctx.rctx.alloc_vec(count_ku, "PRC NURBS surface U knot")?;
        for _ in 0..count_ku {
            knots_u.push(reader.read_double()?);
        }
        let mut knots_v = gctx.rctx.alloc_vec(count_kv, "PRC NURBS surface V knot")?;
        for _ in 0..count_kv {
            knots_v.push(reader.read_double()?);
        }
        let knot_type = reader.read_u32()?;
        let surface_form = reader.read_u32()?;
        return Ok(Surface::Nurbs {
            content,
            is_rational,
            degree_u,
            degree_v,
            count_u,
            count_v,
            control_points,
            knots_u,
            knots_v,
            knot_type,
            surface_form,
        });
    }

    if tag == prc_type::SURF_PLANE {
        let transform = read_transform_3d(reader)?;
        let domain = read_domain(reader)?;
        let u_coeff_a = reader.read_double()?;
        let v_coeff_a = reader.read_double()?;
        let u_coeff_b = reader.read_double()?;
        let v_coeff_b = reader.read_double()?;
        return Ok(Surface::Plane(SurfacePlane {
            content,
            transform,
            domain,
            u_coeff_a,
            v_coeff_a,
            u_coeff_b,
            v_coeff_b,
        }));
    }

    let transform = if reader.read_bool()? {
        Some(read_transform_3d(reader)?)
    } else {
        None
    };
    let uv = read_uv_param(reader)?;

    match tag {
        prc_type::SURF_CYLINDER => Ok(Surface::Cylinder {
            content,
            transform,
            uv,
            radius: reader.read_double()?,
        }),
        prc_type::SURF_CONE => Ok(Surface::Cone {
            content,
            transform,
            uv,
            bottom_radius: reader.read_double()?,
            semi_angle: reader.read_double()?,
        }),
        prc_type::SURF_SPHERE => Ok(Surface::Sphere {
            content,
            transform,
            uv,
            radius: reader.read_double()?,
        }),
        prc_type::SURF_TORUS => Ok(Surface::Torus {
            content,
            transform,
            uv,
            major_radius: reader.read_double()?,
            minor_radius: reader.read_double()?,
        }),
        prc_type::SURF_EXTRUSION => Ok(Surface::Extrusion {
            content,
            transform,
            uv,
            sweep_vector: reader.read_vec3()?,
            base_curve: curves::read_ptr_curve(reader, gctx)?,
        }),
        prc_type::SURF_REVOLUTION => Ok(Surface::Revolution {
            content,
            transform,
            uv,
            tolerance: reader.read_double()?,
            origin: reader.read_vec3()?,
            x_dir: reader.read_vec3()?,
            y_dir: reader.read_vec3()?,
            base_curve: curves::read_ptr_curve(reader, gctx)?,
        }),
        prc_type::SURF_RULED => Ok(Surface::Ruled {
            content,
            transform,
            uv,
            first_curve: curves::read_ptr_curve(reader, gctx)?,
            second_curve: curves::read_ptr_curve(reader, gctx)?,
        }),
        prc_type::SURF_FROM_CURVES => Ok(Surface::FromCurves {
            content,
            transform,
            uv,
            origin: reader.read_vec3()?,
            first_curve: curves::read_ptr_curve(reader, gctx)?,
            second_curve: curves::read_ptr_curve(reader, gctx)?,
        }),
        prc_type::SURF_OFFSET => Ok(Surface::Offset {
            content,
            transform,
            uv,
            base_surface: read_ptr_surface(reader, gctx)?,
            offset_distance: reader.read_double()?,
        }),
        prc_type::SURF_PIPE => Ok(Surface::Pipe {
            content,
            transform,
            uv,
            center_curve: curves::read_ptr_curve(reader, gctx)?,
            origin_curve: curves::read_ptr_curve(reader, gctx)?,
            radius: reader.read_double()?,
        }),
        prc_type::SURF_CYLINDRICAL => Ok(Surface::Cylindrical {
            content,
            transform,
            uv,
            base_surface: read_ptr_surface(reader, gctx)?,
            tolerance: reader.read_double()?,
        }),
        prc_type::SURF_TRANSFORM => Ok(Surface::Transform {
            content,
            transform,
            uv,
            base_surface: read_ptr_surface(reader, gctx)?,
            math_fn: curves::read_math_3d(reader, gctx)?,
        }),
        prc_type::SURF_BLEND01 => Ok(Surface::Blend01 {
            content,
            transform,
            uv,
            center_curve: curves::read_ptr_curve(reader, gctx)?,
            origin_curve: curves::read_ptr_curve(reader, gctx)?,
            tangent_curve: curves::read_ptr_curve(reader, gctx)?,
        }),
        prc_type::SURF_BLEND02 => Ok(Surface::Blend02 {
            content,
            transform,
            uv,
            bound_surface_0: read_ptr_surface(reader, gctx)?,
            bound_curve_0: curves::read_ptr_curve(reader, gctx)?,
            bound_surface_1: read_ptr_surface(reader, gctx)?,
            bound_curve_1: curves::read_ptr_curve(reader, gctx)?,
            center_curve: curves::read_ptr_curve(reader, gctx)?,
            center_curve_sense: reader.read_bool()?,
            bound_surface_0_sense: reader.read_bool()?,
            bound_surface_1_sense: reader.read_bool()?,
            radius_0: reader.read_double()?,
            radius_1: reader.read_double()?,
            cliff_surface_0: read_ptr_surface(reader, gctx)?,
            cliff_surface_1: read_ptr_surface(reader, gctx)?,
            param_type: reader.read_u8()?,
        }),
        prc_type::SURF_BLEND03 => {
            let count_i32 = reader.read_i32()?;
            let count = usize::try_from(count_i32).map_err(|_| {
                BitError::invalid(tag_start, format!("SURF_Blend03 count {count_i32}"))
            })?;
            let min_bits = count
                .checked_mul(32)
                .ok_or_else(|| BitError::invalid(tag_start, "SURF_Blend03 size overflow"))?;
            if min_bits > reader.bits_left() {
                return Err(BitError::truncated(
                    tag_start,
                    format!("SURF_Blend03 count {count} exceeds remaining bits"),
                ));
            }
            let mut parameters = gctx.rctx.alloc_vec(count, "PRC blend03 param")?;
            for _ in 0..count {
                parameters.push(reader.read_double()?);
            }
            let mut multiplicities = gctx.rctx.alloc_vec(count, "PRC blend03 mult")?;
            for _ in 0..count {
                multiplicities.push(reader.read_i32()?);
            }
            let tri_count = count
                .checked_mul(3)
                .ok_or_else(|| BitError::invalid(tag_start, "SURF_Blend03 triple overflow"))?;
            let mut points = gctx.rctx.alloc_vec(tri_count, "PRC blend03 point")?;
            for _ in 0..tri_count {
                points.push(reader.read_vec3()?);
            }
            let mut angles = gctx.rctx.alloc_vec(count, "PRC blend03 angle")?;
            for _ in 0..count {
                angles.push(reader.read_double()?);
            }
            let mut tangents = gctx.rctx.alloc_vec(tri_count, "PRC blend03 tangent")?;
            for _ in 0..tri_count {
                tangents.push(reader.read_vec3()?);
            }
            let mut d_angles = gctx.rctx.alloc_vec(count, "PRC blend03 d_angle")?;
            for _ in 0..count {
                d_angles.push(reader.read_double()?);
            }
            let mut d2s = gctx.rctx.alloc_vec(tri_count, "PRC blend03 d2")?;
            for _ in 0..tri_count {
                d2s.push(reader.read_vec3()?);
            }
            let mut d2_angles = gctx.rctx.alloc_vec(count, "PRC blend03 d2_angle")?;
            for _ in 0..count {
                d2_angles.push(reader.read_double()?);
            }
            let rail_2_parameter_v = reader.read_double()?;
            let trim_v_min = reader.read_double()?;
            let trim_v_max = reader.read_double()?;
            let reserved_int = [
                reader.read_i32()?,
                reader.read_i32()?,
                reader.read_i32()?,
                reader.read_i32()?,
                reader.read_i32()?,
                reader.read_i32()?,
            ];
            let reserved_char = [reader.read_u8()?, reader.read_u8()?, reader.read_u8()?];
            let supp_count = reader.read_length(1)?;
            let mut supplemental_doubles = gctx
                .rctx
                .alloc_vec(supp_count, "PRC blend03 supplemental")?;
            for _ in 0..supp_count {
                supplemental_doubles.push(reader.read_double()?);
            }
            let mut stations = gctx.rctx.alloc_vec(count, "PRC blend03 station")?;
            let oob = || BitError::invalid(0, "blend03 station index out of range");
            for k in 0..count {
                let at = |offset: usize| {
                    k.checked_mul(3)
                        .and_then(|base| base.checked_add(offset))
                        .ok_or_else(|| BitError::invalid(0, "blend03 station index overflow"))
                };
                let (base, b1, b2) = (at(0)?, at(1)?, at(2)?);
                stations.push(Blend03Station {
                    parameter: parameters.get(k).copied().ok_or_else(oob)?,
                    multiplicity: multiplicities.get(k).copied().ok_or_else(oob)?,
                    rail_1: points.get(base).copied().ok_or_else(oob)?,
                    rail_2: points.get(b1).copied().ok_or_else(oob)?,
                    center: points.get(b2).copied().ok_or_else(oob)?,
                    angle: angles.get(k).copied().ok_or_else(oob)?,
                    d_rail_1: tangents.get(base).copied().ok_or_else(oob)?,
                    d_rail_2: tangents.get(b1).copied().ok_or_else(oob)?,
                    d_center: tangents.get(b2).copied().ok_or_else(oob)?,
                    d_angle: d_angles.get(k).copied().ok_or_else(oob)?,
                    d2_rail_1: d2s.get(base).copied().ok_or_else(oob)?,
                    d2_rail_2: d2s.get(b1).copied().ok_or_else(oob)?,
                    d2_center: d2s.get(b2).copied().ok_or_else(oob)?,
                    d2_angle: d2_angles.get(k).copied().ok_or_else(oob)?,
                });
            }
            Ok(Surface::Blend03 {
                content,
                transform,
                uv,
                stations,
                rail_2_parameter_v,
                trim_v_min,
                trim_v_max,
                reserved_int,
                reserved_char,
                supplemental_doubles,
            })
        }
        other => Err(BitError::unsupported(
            tag_start,
            format!("unsupported surface type {other}"),
        )),
    }
}
