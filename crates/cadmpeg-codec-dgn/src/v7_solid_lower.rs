// SPDX-License-Identifier: Apache-2.0
//! Lowering of V7 ISFF Type 18 (3D surface) and Type 19 (3D solid) complexes:
//! projection extrusions, revolutions, and ruled/cross-section lofts.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::{BodyId, TessellationId};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, UnitVector3};
use cadmpeg_ir::tessellation::{Meshed, ShadedVertex, Tessellation, TessellationMesh};
use cadmpeg_ir::topology::{BodyKind, Color, LoopRing, Sense};
use cadmpeg_ir::transform::Turn;

use crate::v7_elements::V7Element;
use crate::v7_surface_lower::{
    add, alloc_vertex, build_knot_vector, centroid, col, dedup_ring, emit_cone_or_cylinder_brep,
    emit_line_edge_pts, eval_curve_1d, next_idx, ortho_ref_dir, polygon_plane, pt3, scale_vec, sub,
    vec3, vec_cross, vec_dot, vec_norm, BrepScratch, ConeBrepSpec, SurfaceLowerEnv,
    SurfaceLowerOutcome, CIRCLE_RATIO_TOL, DEGENERATE_LEN_TOL, PLANAR_TOL_MM,
};

const TRI_AREA_TOL: f64 = 1e-12;
const NORMAL_LEN_TOL: f64 = 1e-12;
const ARC_SEG_LEN_TOL: f64 = 1e-12;
/// Maximum number of samples generated along a curved profile during tessellation.
// resource-cap: MAX_PROFILE_SAMPLES = 2
const MAX_PROFILE_SAMPLES: usize = 256;
/// Default segment count for full-circle / full-revolution tessellations.
const DEFAULT_REV_SEGMENTS: usize = 32;
/// Maximum number of azimuthal segments for revolution tessellation.
// resource-cap: MAX_REV_SEGMENTS = 1
const MAX_REV_SEGMENTS: usize = 128;

/// Lowers an ISFF Type 18 (3D Surface) or Type 19 (3D Solid) complex element.
pub(crate) fn lower_surface_or_solid(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    def_id: &cadmpeg_ir::ids::ProductDefinitionId,
    is_solid: bool,
    subtype: u8,
    sweep_rad: Option<f64>,
    children: &[V7Element],
) -> Result<SurfaceLowerOutcome, CodecError> {
    let mut out = SurfaceLowerOutcome::default();
    let kind_label = if is_solid { "SOLID" } else { "SURFACE" };
    match subtype {
        // Projection (extrusion) between two matching profiles.
        0 => lower_projection(env, def_id, is_solid, kind_label, children, &mut out)?,
        // Revolution of a profile curve about an axis.
        8 => lower_revolution(
            env, def_id, is_solid, kind_label, sweep_rad, children, &mut out,
        )?,
        // Ruled / cross-section loft across 2+ profiles.
        1 | 2 | 4 | 9 => {
            lower_ruled_loft(
                env, def_id, is_solid, kind_label, subtype, children, &mut out,
            )?;
        }
        other => {
            out.pending_notes.push(format!(
                "V7 Type {} 3D {kind_label} subtype {other} is not yet decoded",
                if is_solid { 19 } else { 18 }
            ));
        }
    }
    Ok(out)
}

#[derive(Debug, Clone)]
struct SampledProfile {
    points: Vec<[f64; 3]>,
    closed: bool,
}

fn lower_projection(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    def_id: &cadmpeg_ir::ids::ProductDefinitionId,
    is_solid: bool,
    kind_label: &str,
    children: &[V7Element],
    out: &mut SurfaceLowerOutcome,
) -> Result<(), CodecError> {
    if children.len() < 2 {
        out.pending_notes.push(format!(
            "V7 Type {} projection {kind_label} has fewer than 2 boundary profiles",
            if is_solid { 19 } else { 18 }
        ));
        return Ok(());
    }

    // Exact analytic fast path 1: matching circular Ellipse profiles -> CylinderSurface.
    if children.len() == 2 {
        if let (
            V7Element::Ellipse {
                primary_uor: p1,
                secondary_uor: s1,
                frame: f1,
                origin_uor: o1,
                ..
            },
            V7Element::Ellipse {
                primary_uor: p2,
                secondary_uor: s2,
                origin_uor: o2,
                ..
            },
        ) = (&children[0], &children[1])
        {
            let r1 = (env.length_mm)(*p1);
            let r1s = (env.length_mm)(*s1);
            let r2 = (env.length_mm)(*p2);
            let r2s = (env.length_mm)(*s2);
            if r1 > DEGENERATE_LEN_TOL
                && (r1 - r1s).abs() <= CIRCLE_RATIO_TOL * r1
                && (r2 - r2s).abs() <= CIRCLE_RATIO_TOL * r2
                && (r1 - r2).abs() <= CIRCLE_RATIO_TOL * r1.max(r2)
            {
                let c1 = (env.point_mm)(*o1);
                let c2 = (env.point_mm)(*o2);
                let d = sub(c2, c1);
                let height = vec_norm(d);
                if height > DEGENERATE_LEN_TOL {
                    let axis = scale_vec(d, 1.0 / height);
                    let ref_dir = ortho_ref_dir(axis, (env.vec_to_local)(col(*f1, 0)));
                    let spec = ConeBrepSpec {
                        origin: c1,
                        axis,
                        ref_dir,
                        height,
                        r0: 0.5 * (r1 + r2),
                        r1: 0.5 * (r1 + r2),
                        closed: is_solid,
                        label: if is_solid {
                            "PROJECTION_SOLID"
                        } else {
                            "PROJECTION_SURFACE"
                        },
                        kind: if is_solid {
                            BodyKind::Solid
                        } else {
                            BodyKind::Sheet
                        },
                    };
                    if let Some(bid) = emit_cone_or_cylinder_brep(env, &spec)? {
                        out.body_ids.push(bid);
                        out.bodies = 1;
                        return Ok(());
                    }
                }
            }
        }

        // Exact analytic fast path 2: matching planar Shape profiles -> PlaneSurface prism.
        if let (Some(ring0), Some(ring1)) = (
            extract_polygon_ring(env, &children[0]),
            extract_polygon_ring(env, &children[1]),
        ) {
            if ring0.len() == ring1.len() && ring0.len() >= 3 {
                let delta = sub(ring1[0], ring0[0]);
                let d_len = vec_norm(delta);
                let translated = d_len > DEGENERATE_LEN_TOL
                    && ring0.iter().zip(ring1.iter()).all(|(&a, &b)| {
                        vec_norm(sub(sub(b, a), delta)) <= PLANAR_TOL_MM.max(1e-5 * d_len)
                    });
                if translated {
                    if let Some(bid) = emit_prism_brep(
                        env,
                        &ring0,
                        &ring1,
                        delta,
                        is_solid,
                        if is_solid {
                            "PROJECTION_SOLID"
                        } else {
                            "PROJECTION_SURFACE"
                        },
                    )? {
                        out.body_ids.push(bid);
                        out.bodies = 1;
                        return Ok(());
                    }
                }
            }
        }
    }

    // General fallback: watertight tessellation between start and end profiles.
    let Some(p0) = sample_profile(env, &children[0], DEFAULT_REV_SEGMENTS) else {
        out.pending_notes.push(format!(
            "V7 Type {} projection {kind_label} contains an unlowerable start profile",
            if is_solid { 19 } else { 18 }
        ));
        return Ok(());
    };
    let Some(p1) = sample_profile(env, &children[1], DEFAULT_REV_SEGMENTS) else {
        out.pending_notes.push(format!(
            "V7 Type {} projection {kind_label} contains an unlowerable end profile",
            if is_solid { 19 } else { 18 }
        ));
        return Ok(());
    };
    let closed = p0.closed && p1.closed;
    let target_n = p0
        .points
        .len()
        .max(p1.points.len())
        .clamp(2, MAX_PROFILE_SAMPLES);
    let r0 = resample_profile(&p0.points, target_n, closed);
    let r1 = resample_profile(&p1.points, target_n, closed);
    let name = if is_solid {
        "PROJECTION_SOLID"
    } else {
        "PROJECTION_SURFACE"
    };
    if let Some(tid) =
        emit_loft_tessellation(env, def_id, &[r0, r1], closed, is_solid && closed, name)?
    {
        out.tessellation_ids.push(tid);
        out.tessellations = 1;
    } else {
        out.failures = 1;
    }
    Ok(())
}

fn lower_revolution(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    def_id: &cadmpeg_ir::ids::ProductDefinitionId,
    is_solid: bool,
    kind_label: &str,
    sweep_rad: Option<f64>,
    children: &[V7Element],
    out: &mut SurfaceLowerOutcome,
) -> Result<(), CodecError> {
    if children.is_empty() {
        out.pending_notes.push(format!(
            "V7 Type {} revolution {kind_label} has no profile element",
            if is_solid { 19 } else { 18 }
        ));
        return Ok(());
    }
    let (profile_elem, axis_origin, axis_dir) = if children.len() >= 2 {
        if let V7Element::Line { p0_uor, p1_uor, .. } = &children[0] {
            let a0 = (env.point_mm)(*p0_uor);
            let a1 = (env.point_mm)(*p1_uor);
            let d = sub(a1, a0);
            let len = vec_norm(d);
            if len > DEGENERATE_LEN_TOL {
                (&children[1], a0, scale_vec(d, 1.0 / len))
            } else {
                (&children[1], [0.0, 0.0, 0.0], [0.0, 0.0, 1.0])
            }
        } else if let Some(V7Element::Line { p0_uor, p1_uor, .. }) = children.last() {
            let a0 = (env.point_mm)(*p0_uor);
            let a1 = (env.point_mm)(*p1_uor);
            let d = sub(a1, a0);
            let len = vec_norm(d);
            if len > DEGENERATE_LEN_TOL {
                (&children[0], a0, scale_vec(d, 1.0 / len))
            } else {
                (&children[0], [0.0, 0.0, 0.0], [0.0, 0.0, 1.0])
            }
        } else {
            (&children[0], [0.0, 0.0, 0.0], [0.0, 0.0, 1.0])
        }
    } else {
        (&children[0], [0.0, 0.0, 0.0], [0.0, 0.0, 1.0])
    };

    let Some(profile) = sample_profile(env, profile_elem, DEFAULT_REV_SEGMENTS) else {
        out.pending_notes.push(format!(
            "V7 Type {} revolution {kind_label} contains an unlowerable profile",
            if is_solid { 19 } else { 18 }
        ));
        return Ok(());
    };
    let sweep = sweep_rad.unwrap_or(TAU).clamp(-TAU, TAU);
    let full = cadmpeg_ir::scalar::is_full_turn(sweep, 1e-4);
    let segs = rounded_segment_count(
        (sweep.abs() / TAU) * usize_to_f64(DEFAULT_REV_SEGMENTS),
        3,
        MAX_REV_SEGMENTS,
    );
    let name = if is_solid {
        "REVOLUTION_SOLID"
    } else {
        "REVOLUTION_SURFACE"
    };
    if let Some(tid) = emit_revolution_tessellation(
        env,
        def_id,
        &RevParams {
            profile: &profile.points,
            closed_profile: profile.closed,
            axis_origin,
            axis_dir,
            sweep_rad: sweep,
            full_sweep: full,
            segs,
            cap_solid: is_solid,
            name,
        },
    )? {
        out.tessellation_ids.push(tid);
        out.tessellations = 1;
    } else {
        out.pending_notes.push(format!(
            "V7 Type {} revolution {kind_label} produced no non-degenerate triangles",
            if is_solid { 19 } else { 18 }
        ));
    }
    Ok(())
}

fn lower_ruled_loft(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    def_id: &cadmpeg_ir::ids::ProductDefinitionId,
    is_solid: bool,
    kind_label: &str,
    subtype: u8,
    children: &[V7Element],
    out: &mut SurfaceLowerOutcome,
) -> Result<(), CodecError> {
    if children.len() < 2 {
        out.pending_notes.push(format!(
            "V7 Type {} {kind_label} subtype {subtype} has fewer than 2 cross-section profiles",
            if is_solid { 19 } else { 18 }
        ));
        return Ok(());
    }
    let mut sampled = Vec::with_capacity(children.len());
    for child in children {
        let Some(p) = sample_profile(env, child, DEFAULT_REV_SEGMENTS) else {
            out.pending_notes.push(format!(
                "V7 Type {} {kind_label} subtype {subtype} contains an unsupported cross-section profile",
                if is_solid { 19 } else { 18 }
            ));
            return Ok(());
        };
        sampled.push(p);
    }
    let closed = sampled.iter().all(|p| p.closed);
    let target_n = sampled
        .iter()
        .map(|p| p.points.len())
        .max()
        .unwrap_or(2)
        .clamp(2, MAX_PROFILE_SAMPLES);
    let rings: Vec<Vec<[f64; 3]>> = sampled
        .iter()
        .map(|p| resample_profile(&p.points, target_n, closed))
        .collect();
    let name = if is_solid {
        "LOFT_SOLID"
    } else {
        "LOFT_SURFACE"
    };
    if let Some(tid) =
        emit_loft_tessellation(env, def_id, &rings, closed, is_solid && closed, name)?
    {
        out.tessellation_ids.push(tid);
        out.tessellations = 1;
    } else {
        out.pending_notes.push(format!(
            "V7 Type {} {kind_label} subtype {subtype} produced no non-degenerate triangles",
            if is_solid { 19 } else { 18 }
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Analytic B-rep Builders (Cylinder / Cone / Prism)
// ---------------------------------------------------------------------------

fn emit_prism_brep(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    ring0: &[[f64; 3]],
    ring1: &[[f64; 3]],
    delta: [f64; 3],
    closed: bool,
    label: &str,
) -> Result<Option<BodyId>, CodecError> {
    let Some((mut n_base, u_base)) = polygon_plane(ring0) else {
        return Ok(None);
    };
    let (bot_pts, top_pts) = if vec_dot(n_base, delta) < 0.0 {
        n_base = scale_vec(n_base, -1.0);
        let mut b_rev = ring0.to_vec();
        let mut t_rev = ring1.to_vec();
        b_rev.reverse();
        t_rev.reverse();
        (b_rev, t_rev)
    } else {
        (ring0.to_vec(), ring1.to_vec())
    };
    if vec_dot(n_base, delta).abs() <= DEGENERATE_LEN_TOL {
        return Ok(None);
    }
    let m = bot_pts.len();
    let mut b = BrepScratch::new();
    let mut vb = Vec::with_capacity(m);
    let mut vt = Vec::with_capacity(m);
    for i in 0..m {
        vb.push(alloc_vertex(env, bot_pts[i])?);
        vt.push(alloc_vertex(env, top_pts[i])?);
    }
    let mut eb = Vec::with_capacity(m);
    let mut et = Vec::with_capacity(m);
    let mut ev = Vec::with_capacity(m);
    for i in 0..m {
        let next = next_idx(i, m);
        let (Some(e_b), Some(e_t), Some(e_v)) = (
            emit_line_edge_pts(env, bot_pts[i], bot_pts[next], &vb[i], &vb[next])?,
            emit_line_edge_pts(env, top_pts[i], top_pts[next], &vt[i], &vt[next])?,
            emit_line_edge_pts(env, bot_pts[i], top_pts[i], &vb[i], &vt[i])?,
        ) else {
            return Ok(None);
        };
        eb.push(e_b);
        et.push(e_t);
        ev.push(e_v);
    }

    let mut side_bot_ce = Vec::with_capacity(m);
    let mut side_top_ce = Vec::with_capacity(m);
    let mut side_left_ce = Vec::with_capacity(m);
    let mut side_right_ce = Vec::with_capacity(m);

    for i in 0..m {
        let next = next_idx(i, m);
        let u_vec = sub(bot_pts[next], bot_pts[i]);
        let v_vec = sub(top_pts[i], bot_pts[i]);
        let normal_raw = vec_cross(u_vec, v_vec);
        let n_len = vec_norm(normal_raw);
        let u_len = vec_norm(u_vec);
        if n_len <= DEGENERATE_LEN_TOL || u_len <= DEGENERATE_LEN_TOL {
            return Ok(None);
        }
        let s_normal = scale_vec(normal_raw, 1.0 / n_len);
        let s_u = scale_vec(u_vec, 1.0 / u_len);
        let Ok(plane) = PlaneSurface::try_new(pt3(bot_pts[i]), vec3(s_normal), vec3(s_u)) else {
            return Ok(None);
        };
        let s_v = vec_cross(s_normal, s_u);
        let project = |p: [f64; 3]| {
            let rel = sub(p, bot_pts[i]);
            [vec_dot(rel, s_u), vec_dot(rel, s_v)]
        };
        let p0 = project(bot_pts[i]);
        let p1 = project(bot_pts[next]);
        let p2 = project(top_pts[next]);
        let p3 = project(top_pts[i]);

        let surf_id = b.add_surface(env, SolvedSurfaceGeometry::Plane(plane))?;
        let f_id = BrepScratch::alloc_face_id(env)?;
        let l_id = BrepScratch::alloc_loop_id(env)?;
        let (Some(pc0), Some(pc1), Some(pc2), Some(pc3)) = (
            BrepScratch::add_pcurve_segment(env, p0, p1)?,
            BrepScratch::add_pcurve_segment(env, p1, p2)?,
            BrepScratch::add_pcurve_segment(env, p2, p3)?,
            BrepScratch::add_pcurve_segment(env, p3, p0)?,
        ) else {
            return Ok(None);
        };
        let (cb, cb_id) = b.add_coedge(env, l_id.clone(), eb[i].clone(), Sense::Forward, pc0)?;
        let (cr, cr_id) = b.add_coedge(env, l_id.clone(), ev[next].clone(), Sense::Forward, pc1)?;
        let (ct, ct_id) = b.add_coedge(env, l_id.clone(), et[i].clone(), Sense::Reversed, pc2)?;
        let (cl, cl_id) = b.add_coedge(env, l_id.clone(), ev[i].clone(), Sense::Reversed, pc3)?;
        let Ok(ring) = LoopRing::new(vec![cb_id, cr_id, ct_id, cl_id], Vec::new()) else {
            return Ok(None);
        };
        b.push_face(f_id, surf_id, l_id, ring)?;
        side_bot_ce.push(cb);
        side_top_ce.push(ct);
        side_right_ce.push(cr);
        side_left_ce.push(cl);
    }

    for (i, &right_ce) in side_right_ce.iter().enumerate() {
        let next = next_idx(i, m);
        b.pair_coedges(right_ce, side_left_ce[next]);
    }

    if closed {
        let neg_n = scale_vec(n_base, -1.0);
        let Ok(bot_plane) = PlaneSurface::try_new(pt3(bot_pts[0]), vec3(neg_n), vec3(u_base))
        else {
            return Ok(None);
        };
        let bot_v = vec_cross(neg_n, u_base);
        let bot_proj = |p: [f64; 3]| {
            let rel = sub(p, bot_pts[0]);
            [vec_dot(rel, u_base), vec_dot(rel, bot_v)]
        };
        let bot_surf = b.add_surface(env, SolvedSurfaceGeometry::Plane(bot_plane))?;
        let f_bot = BrepScratch::alloc_face_id(env)?;
        let l_bot = BrepScratch::alloc_loop_id(env)?;
        let mut bot_ids = Vec::with_capacity(m);
        for i in (0..m).rev() {
            let next = next_idx(i, m);
            let Some(pc) = BrepScratch::add_pcurve_segment(
                env,
                bot_proj(bot_pts[next]),
                bot_proj(bot_pts[i]),
            )?
            else {
                return Ok(None);
            };
            let (ce_idx, ce_id) =
                b.add_coedge(env, l_bot.clone(), eb[i].clone(), Sense::Reversed, pc)?;
            b.pair_coedges(side_bot_ce[i], ce_idx);
            bot_ids.push(ce_id);
        }
        let Ok(r_bot) = LoopRing::new(bot_ids, Vec::new()) else {
            return Ok(None);
        };
        b.push_face(f_bot, bot_surf, l_bot, r_bot)?;

        let Ok(top_plane) = PlaneSurface::try_new(pt3(top_pts[0]), vec3(n_base), vec3(u_base))
        else {
            return Ok(None);
        };
        let top_v = vec_cross(n_base, u_base);
        let top_proj = |p: [f64; 3]| {
            let rel = sub(p, top_pts[0]);
            [vec_dot(rel, u_base), vec_dot(rel, top_v)]
        };
        let top_surf = b.add_surface(env, SolvedSurfaceGeometry::Plane(top_plane))?;
        let f_top = BrepScratch::alloc_face_id(env)?;
        let l_top = BrepScratch::alloc_loop_id(env)?;
        let mut top_ids = Vec::with_capacity(m);
        for i in 0..m {
            let next = next_idx(i, m);
            let Some(pc) = BrepScratch::add_pcurve_segment(
                env,
                top_proj(top_pts[i]),
                top_proj(top_pts[next]),
            )?
            else {
                return Ok(None);
            };
            let (ce_idx, ce_id) =
                b.add_coedge(env, l_top.clone(), et[i].clone(), Sense::Forward, pc)?;
            b.pair_coedges(side_top_ce[i], ce_idx);
            top_ids.push(ce_id);
        }
        let Ok(r_top) = LoopRing::new(top_ids, Vec::new()) else {
            return Ok(None);
        };
        b.push_face(f_top, top_surf, l_top, r_top)?;
    }

    let kind = if closed {
        BodyKind::Solid
    } else {
        BodyKind::Sheet
    };
    let color = Color::from_rgba8(env.rgb[0], env.rgb[1], env.rgb[2], 255);
    b.finish_multi(env, label, kind, color).map(Some)
}

// ---------------------------------------------------------------------------
// Tessellation Builders (Projection Fallback / Revolution / Ruled Loft)
// ---------------------------------------------------------------------------

fn emit_loft_tessellation(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    def_id: &cadmpeg_ir::ids::ProductDefinitionId,
    rings: &[Vec<[f64; 3]>],
    closed_ring: bool,
    cap_ends: bool,
    name: &str,
) -> Result<Option<TessellationId>, CodecError> {
    if rings.len() < 2 {
        return Ok(None);
    }
    let ring_len = rings[0].len();
    if ring_len < 2 || rings.iter().any(|r| r.len() != ring_len) {
        return Ok(None);
    }
    let mut positions: Vec<[f64; 3]> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    let mut ring_bases = Vec::with_capacity(rings.len());
    for ring in rings {
        let Ok(base) = u32::try_from(positions.len()) else {
            return Ok(None);
        };
        ring_bases.push(base);
        positions.extend_from_slice(ring);
    }
    let seg_count = if closed_ring {
        ring_len
    } else if let Some(cnt) = ring_len.checked_sub(1) {
        cnt
    } else {
        return Ok(None);
    };
    let Some(ring_count) = rings.len().checked_sub(1) else {
        return Ok(None);
    };
    for r in 0..ring_count {
        let b0 = ring_bases[r];
        let b1 = ring_bases[r.checked_add(1).unwrap_or(r)];
        for i in 0..seg_count {
            let next_i = next_idx(i, ring_len);
            let (Ok(i_u), Ok(j_u)) = (u32::try_from(i), u32::try_from(next_i)) else {
                continue;
            };
            let (Some(i00), Some(i01), Some(i11), Some(i10)) = (
                b0.checked_add(i_u),
                b0.checked_add(j_u),
                b1.checked_add(j_u),
                b1.checked_add(i_u),
            ) else {
                continue;
            };
            push_non_degen_tri(&positions, &mut triangles, i00, i01, i11);
            push_non_degen_tri(&positions, &mut triangles, i00, i11, i10);
        }
    }
    if cap_ends && closed_ring && ring_len >= 3 {
        let start_center = centroid(&rings[0]);
        if let Ok(sc_idx) = u32::try_from(positions.len()) {
            positions.push(start_center);
            let b0 = ring_bases[0];
            for i in 0..ring_len {
                let next_i = next_idx(i, ring_len);
                if let (Ok(iu), Ok(ju)) = (u32::try_from(i), u32::try_from(next_i)) {
                    if let (Some(i01), Some(i00)) = (b0.checked_add(ju), b0.checked_add(iu)) {
                        push_non_degen_tri(&positions, &mut triangles, sc_idx, i01, i00);
                    }
                }
            }
        }
        if let (Some(end_ring), Some(&bn)) = (rings.last(), ring_bases.last()) {
            let end_center = centroid(end_ring);
            if let Ok(ec_idx) = u32::try_from(positions.len()) {
                positions.push(end_center);
                for i in 0..ring_len {
                    let next_i = next_idx(i, ring_len);
                    if let (Ok(iu), Ok(ju)) = (u32::try_from(i), u32::try_from(next_i)) {
                        if let (Some(i00), Some(i01)) = (bn.checked_add(iu), bn.checked_add(ju)) {
                            push_non_degen_tri(&positions, &mut triangles, ec_idx, i00, i01);
                        }
                    }
                }
            }
        }
    }
    finalize_shaded_tessellation(env, def_id, name, &positions, triangles)
}

fn emit_revolution_tessellation(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    def_id: &cadmpeg_ir::ids::ProductDefinitionId,
    params: &RevParams<'_>,
) -> Result<Option<TessellationId>, CodecError> {
    let profile = params.profile;
    let closed_profile = params.closed_profile;
    let axis_origin = params.axis_origin;
    let axis_dir = params.axis_dir;
    let sweep_rad = params.sweep_rad;
    let full_sweep = params.full_sweep;
    let segs = params.segs;
    let cap_solid = params.cap_solid;
    let name = params.name;
    if profile.len() < 2 {
        return Ok(None);
    }
    let slice_count = if full_sweep {
        segs
    } else {
        segs.checked_add(1).unwrap_or(segs)
    };
    let mut positions: Vec<[f64; 3]> = Vec::new();
    let mut rings: Vec<Vec<u32>> = Vec::with_capacity(slice_count);
    let Some(axis) = UnitVector3::new(vec3(axis_dir)) else {
        return Ok(None);
    };
    for s in 0..slice_count {
        let angle = if full_sweep {
            (usize_to_f64(s) / usize_to_f64(segs)) * TAU
        } else {
            (usize_to_f64(s) / usize_to_f64(segs)) * sweep_rad
        };
        let turn = Turn::new(axis, angle);
        let mut ring = Vec::with_capacity(profile.len());
        for &p in profile {
            let arm = turn.vector(vec3(sub(p, axis_origin)));
            let rotated = add(axis_origin, [arm.x, arm.y, arm.z]);
            let Ok(idx) = u32::try_from(positions.len()) else {
                return Ok(None);
            };
            positions.push(rotated);
            ring.push(idx);
        }
        rings.push(ring);
    }

    let mut triangles = Vec::new();
    let prof_len = profile.len();
    let Some(prof_last) = prof_len.checked_sub(1) else {
        return Ok(None);
    };
    let prof_segs = if closed_profile { prof_len } else { prof_last };
    for slice_idx in 0..segs {
        let s_next = if full_sweep {
            next_idx(slice_idx, segs)
        } else {
            slice_idx.checked_add(1).unwrap_or(slice_idx)
        };
        if s_next >= rings.len() {
            break;
        }
        for i in 0..prof_segs {
            let next_i = next_idx(i, prof_len);
            let i00 = rings[slice_idx][i];
            let i10 = rings[s_next][i];
            let i11 = rings[s_next][next_i];
            let i01 = rings[slice_idx][next_i];
            push_non_degen_tri(&positions, &mut triangles, i00, i10, i11);
            push_non_degen_tri(&positions, &mut triangles, i00, i11, i01);
        }
    }

    // Cap open profile ends onto the revolution axis when forming a closed solid.
    if cap_solid && !closed_profile && full_sweep {
        for &end_idx in &[0usize, prof_last] {
            let p_end = profile[end_idx];
            let rel = sub(p_end, axis_origin);
            let proj = add(axis_origin, scale_vec(axis_dir, vec_dot(rel, axis_dir)));
            if vec_norm(sub(p_end, proj)) > DEGENERATE_LEN_TOL {
                if let Ok(pole_idx) = u32::try_from(positions.len()) {
                    positions.push(proj);
                    for slice_idx in 0..segs {
                        let s_next = next_idx(slice_idx, segs);
                        let v_curr = rings[slice_idx][end_idx];
                        let v_next = rings[s_next][end_idx];
                        if end_idx == 0 {
                            push_non_degen_tri(
                                &positions,
                                &mut triangles,
                                pole_idx,
                                v_next,
                                v_curr,
                            );
                        } else {
                            push_non_degen_tri(
                                &positions,
                                &mut triangles,
                                pole_idx,
                                v_curr,
                                v_next,
                            );
                        }
                    }
                }
            }
        }
    }
    finalize_shaded_tessellation(env, def_id, name, &positions, triangles)
}

struct RevParams<'a> {
    profile: &'a [[f64; 3]],
    closed_profile: bool,
    axis_origin: [f64; 3],
    axis_dir: [f64; 3],
    sweep_rad: f64,
    full_sweep: bool,
    segs: usize,
    cap_solid: bool,
    name: &'a str,
}

fn finalize_shaded_tessellation(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    def_id: &cadmpeg_ir::ids::ProductDefinitionId,
    name: &str,
    positions: &[[f64; 3]],
    triangles: Vec<[u32; 3]>,
) -> Result<Option<TessellationId>, CodecError> {
    if triangles.is_empty() || positions.is_empty() {
        return Ok(None);
    }
    let mut normals = vec![[0.0_f64; 3]; positions.len()];
    for &[a, b, c] in &triangles {
        let (Ok(ia), Ok(ib), Ok(ic)) = (usize::try_from(a), usize::try_from(b), usize::try_from(c))
        else {
            continue;
        };
        let n = vec_cross(
            sub(positions[ib], positions[ia]),
            sub(positions[ic], positions[ia]),
        );
        for idx in [ia, ib, ic] {
            normals[idx] = add(normals[idx], n);
        }
    }
    let mut vertices = Vec::with_capacity(positions.len());
    for (&p, &n_acc) in positions.iter().zip(normals.iter()) {
        let len = vec_norm(n_acc);
        let unit = if len.is_finite() && len > NORMAL_LEN_TOL {
            scale_vec(n_acc, 1.0 / len)
        } else {
            [0.0, 0.0, 1.0]
        };
        let (Some(fp), Some(fv)) = (FinitePoint3::new(pt3(p)), FiniteVector3::new(vec3(unit)))
        else {
            return Ok(None);
        };
        vertices.push(ShadedVertex {
            position: fp,
            normal: fv,
        });
    }
    let mesh = TessellationMesh::ShadedList {
        vertices,
        triangles,
    };
    let seq = (env.alloc_seq)()?;
    let tess_id = TessellationId::mint(format!("dgn:model:tessellation#{seq}"))
        .map_err(|e| CodecError::Malformed(format!("invalid tessellation id: {e}")))?;
    let Ok(tess) = Tessellation::from_parts(tess_id.clone(), mesh, Vec::new()) else {
        return Ok(None);
    };
    let color = Color::from_rgba8(env.rgb[0], env.rgb[1], env.rgb[2], 255);
    let tess = tess.with_of(Meshed::Definition {
        definition: def_id.clone(),
        name: NonBlankString::new(name.to_owned()),
        color: Some(color),
        visible: None,
    });
    env.ctx.charge_entities(1, "DGN V7 tessellation")?;
    env.ir.model.tessellations.push(tess);
    Ok(Some(tess_id))
}

fn push_non_degen_tri(
    positions: &[[f64; 3]],
    triangles: &mut Vec<[u32; 3]>,
    a: u32,
    b: u32,
    c: u32,
) {
    if a == b || b == c || c == a {
        return;
    }
    let (Ok(ia), Ok(ib), Ok(ic)) = (usize::try_from(a), usize::try_from(b), usize::try_from(c))
    else {
        return;
    };
    let n = vec_cross(
        sub(positions[ib], positions[ia]),
        sub(positions[ic], positions[ia]),
    );
    if vec_norm(n) > TRI_AREA_TOL {
        triangles.push([a, b, c]);
    }
}

// ---------------------------------------------------------------------------
// Profile Extraction & Sampling
// ---------------------------------------------------------------------------

fn extract_polygon_ring(
    env: &SurfaceLowerEnv<'_, '_, '_>,
    elem: &V7Element,
) -> Option<Vec<[f64; 3]>> {
    match elem {
        V7Element::Shape { vertices_uor, .. } => {
            let mut pts: Vec<[f64; 3]> = vertices_uor.iter().map(|&p| (env.point_mm)(p)).collect();
            dedup_ring(&mut pts);
            (pts.len() >= 3).then_some(pts)
        }
        V7Element::LineString { vertices_uor, .. } => {
            let pts_raw: Vec<[f64; 3]> = vertices_uor.iter().map(|&p| (env.point_mm)(p)).collect();
            if pts_raw.len() >= 4 {
                if let (Some(&f), Some(&l)) = (pts_raw.first(), pts_raw.last()) {
                    if vec_norm(sub(f, l)) <= DEGENERATE_LEN_TOL {
                        let mut pts = pts_raw;
                        dedup_ring(&mut pts);
                        return (pts.len() >= 3).then_some(pts);
                    }
                }
            }
            None
        }
        _ => None,
    }
}

fn sample_profile(
    env: &SurfaceLowerEnv<'_, '_, '_>,
    elem: &V7Element,
    arc_segs: usize,
) -> Option<SampledProfile> {
    match elem {
        V7Element::Line { p0_uor, p1_uor, .. } => Some(SampledProfile {
            points: vec![(env.point_mm)(*p0_uor), (env.point_mm)(*p1_uor)],
            closed: false,
        }),
        V7Element::LineString { vertices_uor, .. } => {
            let mut pts: Vec<[f64; 3]> = vertices_uor.iter().map(|&p| (env.point_mm)(p)).collect();
            let closed = pts.len() >= 4
                && pts
                    .first()
                    .zip(pts.last())
                    .is_some_and(|(&a, &b)| vec_norm(sub(a, b)) <= DEGENERATE_LEN_TOL);
            if closed {
                dedup_ring(&mut pts);
            }
            (pts.len() >= 2).then_some(SampledProfile {
                points: pts,
                closed,
            })
        }
        V7Element::Shape { vertices_uor, .. } => {
            let mut pts: Vec<[f64; 3]> = vertices_uor.iter().map(|&p| (env.point_mm)(p)).collect();
            dedup_ring(&mut pts);
            (pts.len() >= 3).then_some(SampledProfile {
                points: pts,
                closed: true,
            })
        }
        V7Element::Ellipse {
            primary_uor,
            secondary_uor,
            frame,
            origin_uor,
            ..
        } => {
            let origin = (env.point_mm)(*origin_uor);
            let rx = (env.length_mm)(*primary_uor);
            let ry = (env.length_mm)(*secondary_uor);
            let ax = (env.vec_to_local)(col(*frame, 0));
            let ay = (env.vec_to_local)(col(*frame, 1));
            let sample_count = arc_segs.clamp(8, MAX_PROFILE_SAMPLES);
            let mut pts = Vec::with_capacity(sample_count);
            for i in 0..sample_count {
                let theta = (usize_to_f64(i) / usize_to_f64(sample_count)) * TAU;
                let (sin_t, cos_t) = theta.sin_cos();
                pts.push(add(
                    origin,
                    add(scale_vec(ax, rx * cos_t), scale_vec(ay, ry * sin_t)),
                ));
            }
            Some(SampledProfile {
                points: pts,
                closed: true,
            })
        }
        V7Element::Arc {
            start_rad,
            sweep_rad,
            primary_uor,
            secondary_uor,
            frame,
            origin_uor,
            ..
        } => {
            let origin = (env.point_mm)(*origin_uor);
            let rx = (env.length_mm)(*primary_uor);
            let ry = (env.length_mm)(*secondary_uor);
            let ax = (env.vec_to_local)(col(*frame, 0));
            let ay = (env.vec_to_local)(col(*frame, 1));
            let full = cadmpeg_ir::scalar::is_full_turn(*sweep_rad, 1e-4);
            let sample_count = rounded_segment_count(
                (sweep_rad.abs() / TAU) * usize_to_f64(arc_segs),
                4,
                MAX_PROFILE_SAMPLES,
            );
            let count = if full {
                sample_count
            } else {
                sample_count.checked_add(1).unwrap_or(sample_count)
            };
            let mut pts = Vec::with_capacity(count);
            for i in 0..count {
                let theta = start_rad + (usize_to_f64(i) / usize_to_f64(sample_count)) * sweep_rad;
                let (sin_t, cos_t) = theta.sin_cos();
                pts.push(add(
                    origin,
                    add(scale_vec(ax, rx * cos_t), scale_vec(ay, ry * sin_t)),
                ));
            }
            Some(SampledProfile {
                points: pts,
                closed: full,
            })
        }
        V7Element::ParametricCurve { vertices_uor, .. } => {
            let interior_len = vertices_uor.len().checked_sub(2)?;
            let pts: Vec<[f64; 3]> = vertices_uor
                .iter()
                .skip(1)
                .take(interior_len)
                .map(|&p| (env.point_mm)(p))
                .collect();
            (pts.len() >= 2).then_some(SampledProfile {
                points: pts,
                closed: false,
            })
        }
        V7Element::BSplineCurve {
            order,
            closed,
            poles_uor,
            knots,
            weights,
            ..
        } => {
            let deg = usize::from(*order).checked_sub(1)?;
            let mm: Vec<[f64; 3]> = poles_uor.iter().map(|&p| (env.point_mm)(p)).collect();
            let full_len = mm.len().checked_add(usize::from(*order))?;
            let kv = build_knot_vector(mm.len(), usize::from(*order), full_len, knots.as_deref())?;
            let t0 = kv[deg];
            let t1 = kv[mm.len()];
            let n = arc_segs.clamp(8, MAX_PROFILE_SAMPLES);
            let count = if *closed {
                n
            } else {
                n.checked_add(1).unwrap_or(n)
            };
            let mut pts = Vec::with_capacity(count);
            for i in 0..count {
                let t = t0 + (usize_to_f64(i) / usize_to_f64(n)) * (t1 - t0);
                pts.push(eval_curve_1d(deg, &kv, &mm, weights.as_deref(), t)?);
            }
            Some(SampledProfile {
                points: pts,
                closed: *closed,
            })
        }
        V7Element::ComplexChain { children, .. } | V7Element::ComplexShape { children, .. } => {
            let closed = matches!(elem, V7Element::ComplexShape { .. });
            let mut pts = Vec::new();
            for child in children {
                let sub_prof = sample_profile(env, child, arc_segs)?;
                for p in sub_prof.points {
                    if pts
                        .last()
                        .is_none_or(|&prev| vec_norm(sub(p, prev)) > DEGENERATE_LEN_TOL)
                    {
                        pts.push(p);
                    }
                }
            }
            if closed {
                dedup_ring(&mut pts);
            }
            (pts.len() >= 2).then_some(SampledProfile {
                points: pts,
                closed,
            })
        }
        _ => None,
    }
}

const FALLBACK_SAMPLE_COUNT_U32: u32 = 256;

fn usize_to_f64(n: usize) -> f64 {
    if let Ok(v) = u32::try_from(n) {
        f64::from(v)
    } else {
        f64::from(FALLBACK_SAMPLE_COUNT_U32)
    }
}

fn rounded_segment_count(raw: f64, min_val: usize, max_val: usize) -> usize {
    if !raw.is_finite() || raw <= usize_to_f64(min_val) {
        return min_val;
    }
    let clamped = raw
        .round()
        .clamp(usize_to_f64(min_val), usize_to_f64(max_val));
    let mut best = min_val;
    while best < max_val && usize_to_f64(best) < clamped {
        let Some(next) = best.checked_add(1) else {
            break;
        };
        best = next;
    }
    best
}

fn resample_profile(pts: &[[f64; 3]], target: usize, closed: bool) -> Vec<[f64; 3]> {
    if pts.len() == target || pts.len() < 2 {
        return pts.to_vec();
    }
    let Some(seg_count) = (if closed {
        Some(pts.len())
    } else {
        pts.len().checked_sub(1)
    }) else {
        return pts.to_vec();
    };
    if seg_count == 0 {
        return pts.to_vec();
    }
    let mut cum = Vec::with_capacity(seg_count.checked_add(1).unwrap_or(seg_count));
    cum.push(0.0_f64);
    for i in 0..seg_count {
        let j = next_idx(i, pts.len());
        let last = cum.last().copied().unwrap_or(0.0);
        cum.push(last + vec_norm(sub(pts[j], pts[i])));
    }
    let total = cum.last().copied().unwrap_or(0.0);
    if total <= DEGENERATE_LEN_TOL {
        return std::iter::repeat_n(pts[0], target).collect();
    }
    let mut out = Vec::with_capacity(target);
    let denom = if closed {
        target
    } else {
        target.checked_sub(1).unwrap_or(1)
    };
    let Some(last_seg) = seg_count.checked_sub(1) else {
        return pts.to_vec();
    };
    for k in 0..target {
        let s = (usize_to_f64(k) / usize_to_f64(denom)) * total;
        let mut seg = 0usize;
        while let Some(next_seg) = seg.checked_add(1).filter(|&ns| ns < seg_count) {
            if cum[next_seg] < s {
                seg = next_seg;
            } else {
                break;
            }
        }
        let s0 = cum[seg];
        let s1 = cum[seg.checked_add(1).unwrap_or(last_seg)];
        let t = if s1 - s0 > ARC_SEG_LEN_TOL {
            (s - s0) / (s1 - s0)
        } else {
            0.0
        };
        let a = pts[seg];
        let b = pts[next_idx(seg, pts.len())];
        out.push(add(a, scale_vec(sub(b, a), t)));
    }
    out
}
