// SPDX-License-Identifier: Apache-2.0
//! Watertight closed tessellation lowering for general BRL-CAD v5 `ID_ELL`
//! ellipsoids and elliptical/oblique `ID_TGC` solids.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::tessellation::{
    fan_indices, Meshed, ShadedTriangle, Tessellation, TessellationMesh,
};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;

use crate::csg::{ParsedEll, ParsedTgc};
use crate::csg_geom::{pt3, v_add, v_cross, v_dot, v_norm, v_scale, v_sub, vec3, MIN_GEOM_EPS};
use crate::ids;

// ---------------------------------------------------------------------------
// Watertight closed tessellations for general ID_ELL and elliptical/oblique ID_TGC
// ---------------------------------------------------------------------------

pub(crate) fn emit_ellipsoid_tessellation(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    ell: &ParsedEll,
    ir: &mut CadIr,
) -> Result<bool, CodecError> {
    const STACKS: usize = 16;
    const INNER_STACKS: u32 = 14;
    const SLICES: usize = 32;

    let det = v_dot(ell.a, v_cross(ell.b, ell.c));
    if !det.is_finite() || det.abs() <= MIN_GEOM_EPS {
        return Ok(false);
    }
    let flip = det < 0.0;

    let mut vertices = Vec::new();
    let mut normals = Vec::new();

    // Inverse-transpose normal matrix columns: n = (b x c) * nx + (c x a) * ny + (a x b) * nz.
    let na = v_cross(ell.b, ell.c);
    let nb = v_cross(ell.c, ell.a);
    let nc = v_cross(ell.a, ell.b);
    let sign = if flip { -1.0 } else { 1.0 };

    let push_sample =
        |ux: f64, uy: f64, uz: f64, vs: &mut Vec<FinitePoint3>, ns: &mut Vec<FiniteVector3>| {
            let p = v_add(
                ell.center,
                v_add(
                    v_scale(ell.a, ux),
                    v_add(v_scale(ell.b, uy), v_scale(ell.c, uz)),
                ),
            );
            let n_raw = v_scale(
                v_add(v_scale(na, ux), v_add(v_scale(nb, uy), v_scale(nc, uz))),
                sign,
            );
            let (Some(fp), Some(n_unit)) = (FinitePoint3::new(pt3(p)), v_norm(n_raw)) else {
                return false;
            };
            let Some(fn_) = FiniteVector3::new(vec3(n_unit)) else {
                return false;
            };
            vs.push(fp);
            ns.push(fn_);
            true
        };

    if !push_sample(0.0, 0.0, -1.0, &mut vertices, &mut normals) {
        return Ok(false);
    }
    for s in 1..STACKS {
        let phi = -FRAC_PI_2
            + PI * (f64::from(u32::try_from(s).unwrap_or(0))
                / f64::from(u32::try_from(STACKS).unwrap_or(1)));
        let (sp, cp) = phi.sin_cos();
        for k in 0..SLICES {
            let theta = TAU
                * (f64::from(u32::try_from(k).unwrap_or(0))
                    / f64::from(u32::try_from(SLICES).unwrap_or(1)));
            let (st, ct) = theta.sin_cos();
            if !push_sample(cp * ct, cp * st, sp, &mut vertices, &mut normals) {
                return Ok(false);
            }
        }
    }
    if !push_sample(0.0, 0.0, 1.0, &mut vertices, &mut normals) {
        return Ok(false);
    }

    let Some(north_usize) = vertices.len().checked_sub(1) else {
        return Ok(false);
    };
    let Ok(north_idx) = u32::try_from(north_usize) else {
        return Ok(false);
    };
    let mut triangles = Vec::new();
    let push_tri = |a: u32,
                    b: u32,
                    c: u32,
                    ns: &[FiniteVector3],
                    out: &mut Vec<ShadedTriangle<FiniteVector3>>| {
        let corners = if flip { [a, c, b] } else { [a, b, c] };
        let tri_n = [
            ns[usize::try_from(corners[0]).unwrap_or(0)],
            ns[usize::try_from(corners[1]).unwrap_or(0)],
            ns[usize::try_from(corners[2]).unwrap_or(0)],
        ];
        out.push(ShadedTriangle {
            corners,
            normals: tri_n,
        });
    };

    let slices_u32 = u32::try_from(SLICES).unwrap_or(1);
    for k in 0..slices_u32 {
        let next_k = if k.checked_add(1) == Some(slices_u32) {
            0
        } else {
            k.checked_add(1).unwrap_or(0)
        };
        let i0 = 1_u32.checked_add(k).unwrap_or(1);
        let i1 = 1_u32.checked_add(next_k).unwrap_or(1);
        push_tri(0, i1, i0, &normals, &mut triangles);
    }
    for s in 0..INNER_STACKS {
        let r0 = 1_u32
            .checked_add(s.checked_mul(slices_u32).unwrap_or(0))
            .unwrap_or(1);
        let r1 = r0.checked_add(slices_u32).unwrap_or(r0);
        for k in 0..slices_u32 {
            let next_k = if k.checked_add(1) == Some(slices_u32) {
                0
            } else {
                k.checked_add(1).unwrap_or(0)
            };
            let a = r0.checked_add(k).unwrap_or(r0);
            let b = r0.checked_add(next_k).unwrap_or(r0);
            let c = r1.checked_add(next_k).unwrap_or(r1);
            let d = r1.checked_add(k).unwrap_or(r1);
            for [a, b, c] in fan_indices([a, b, c, d]) {
                push_tri(a, b, c, &normals, &mut triangles);
            }
        }
    }
    let last_ring = 1_u32
        .checked_add(INNER_STACKS.checked_mul(slices_u32).unwrap_or(0))
        .unwrap_or(1);
    for k in 0..slices_u32 {
        let next_k = if k.checked_add(1) == Some(slices_u32) {
            0
        } else {
            k.checked_add(1).unwrap_or(0)
        };
        let i0 = last_ring.checked_add(k).unwrap_or(last_ring);
        let i1 = last_ring.checked_add(next_k).unwrap_or(last_ring);
        push_tri(north_idx, i0, i1, &normals, &mut triangles);
    }

    emit_shaded_tessellation(ctx, obj_idx, name, color, vertices, triangles, ir)
}

pub(crate) fn emit_tgc_tessellation(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    tgc: &ParsedTgc,
    ir: &mut CadIr,
) -> Result<bool, CodecError> {
    const SLICES: usize = 32;
    let top_center = v_add(tgc.base, tgc.height);
    let base_orient = v_dot(tgc.height, v_cross(tgc.a, tgc.b));
    let top_orient = v_dot(tgc.height, v_cross(tgc.c, tgc.d));
    let orient = if base_orient.abs() > MIN_GEOM_EPS {
        base_orient
    } else {
        top_orient
    };
    if !orient.is_finite() || orient.abs() <= MIN_GEOM_EPS {
        return Ok(false);
    }
    let flip = orient < 0.0;

    let mut vertices = Vec::new();
    let v_cap = SLICES
        .checked_mul(2)
        .and_then(|n| n.checked_add(2))
        .unwrap_or(0);
    if vertices.try_reserve_exact(v_cap).is_err() {
        return Ok(false);
    }
    let Some(bot_c_fp) = FinitePoint3::new(pt3(tgc.base)) else {
        return Ok(false);
    };
    let Some(top_c_fp) = FinitePoint3::new(pt3(top_center)) else {
        return Ok(false);
    };
    vertices.push(bot_c_fp); // index 0
    vertices.push(top_c_fp); // index 1

    let slices_u32 = u32::try_from(SLICES).unwrap_or(1);
    for k in 0..SLICES {
        let theta = TAU * (f64::from(u32::try_from(k).unwrap_or(0)) / f64::from(slices_u32));
        let (st, ct) = theta.sin_cos();
        let pb = v_add(tgc.base, v_add(v_scale(tgc.a, ct), v_scale(tgc.b, st)));
        let Some(fpb) = FinitePoint3::new(pt3(pb)) else {
            return Ok(false);
        };
        vertices.push(fpb);
    }
    for k in 0..SLICES {
        let theta = TAU * (f64::from(u32::try_from(k).unwrap_or(0)) / f64::from(slices_u32));
        let (st, ct) = theta.sin_cos();
        let pt = v_add(top_center, v_add(v_scale(tgc.c, ct), v_scale(tgc.d, st)));
        let Some(fpt) = FinitePoint3::new(pt3(pt)) else {
            return Ok(false);
        };
        vertices.push(fpt);
    }

    let mut triangles = Vec::new();
    let push_face = |a: u32,
                     b: u32,
                     c: u32,
                     vs: &[FinitePoint3],
                     out: &mut Vec<ShadedTriangle<FiniteVector3>>| {
        let corners = if flip { [a, c, b] } else { [a, b, c] };
        let pa = vs[usize::try_from(corners[0]).unwrap_or(0)].get();
        let pb = vs[usize::try_from(corners[1]).unwrap_or(0)].get();
        let pc = vs[usize::try_from(corners[2]).unwrap_or(0)].get();
        let raw_n = v_cross(
            v_sub([pb.x, pb.y, pb.z], [pa.x, pa.y, pa.z]),
            v_sub([pc.x, pc.y, pc.z], [pa.x, pa.y, pa.z]),
        );
        let Some(n_unit) = v_norm(raw_n) else {
            return;
        };
        let Some(fn_) = FiniteVector3::new(vec3(n_unit)) else {
            return;
        };
        out.push(ShadedTriangle {
            corners,
            normals: [fn_, fn_, fn_],
        });
    };

    for k in 0..slices_u32 {
        let next_k = if k.checked_add(1) == Some(slices_u32) {
            0
        } else {
            k.checked_add(1).unwrap_or(0)
        };
        let b0 = 2_u32.checked_add(k).unwrap_or(2);
        let b1 = 2_u32.checked_add(next_k).unwrap_or(2);
        let t0 = 2_u32
            .checked_add(slices_u32)
            .and_then(|s| s.checked_add(k))
            .unwrap_or(2);
        let t1 = 2_u32
            .checked_add(slices_u32)
            .and_then(|s| s.checked_add(next_k))
            .unwrap_or(2);
        push_face(0, b1, b0, &vertices, &mut triangles);
        push_face(1, t0, t1, &vertices, &mut triangles);
        for [a, b, c] in fan_indices([b0, b1, t1, t0]) {
            push_face(a, b, c, &vertices, &mut triangles);
        }
    }

    if triangles.is_empty() {
        return Ok(false);
    }
    emit_shaded_tessellation(ctx, obj_idx, name, color, vertices, triangles, ir)
}

pub(crate) fn emit_shaded_tessellation(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    vertices: Vec<FinitePoint3>,
    triangles: Vec<ShadedTriangle<FiniteVector3>>,
    ir: &mut CadIr,
) -> Result<bool, CodecError> {
    let retained_bytes = vertices
        .len()
        .checked_mul(std::mem::size_of::<FinitePoint3>())
        .and_then(|v| {
            triangles
                .len()
                .checked_mul(std::mem::size_of::<ShadedTriangle<FiniteVector3>>())
                .and_then(|t| v.checked_add(t))
        })
        .ok_or_else(|| CodecError::Malformed("BRL-CAD CSG tessellation byte overflow".into()))?;
    ctx.retain_bytes(u64_from_index(retained_bytes), "retain BRL-CAD CSG mesh")?;

    let mesh = TessellationMesh::CornerShadedList {
        vertices,
        triangles,
    };
    let obj_name = if name.trim().is_empty() {
        None
    } else {
        NonBlankString::new(name.to_owned())
    };
    let tess_id = ids::csg_tessellation(obj_idx);
    let Ok(tess) = Tessellation::from_parts(tess_id, mesh, Vec::new()) else {
        return Ok(false);
    };
    let tess = tess.with_of(Meshed::Definition {
        definition: ids::object(obj_idx),
        name: obj_name,
        color,
        visible: None,
    });
    ctx.charge_entities(1, "BRL-CAD CSG tessellation")?;
    ir.model.tessellations.push(tess);
    Ok(true)
}
