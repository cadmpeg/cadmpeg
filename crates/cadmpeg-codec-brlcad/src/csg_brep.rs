// SPDX-License-Identifier: Apache-2.0
//! Exact closed, orientable, 2-manifold `cadmpeg-ir` B-rep and watertight
//! tessellation dispatch for BRL-CAD v5 analytic CSG primitives.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, LineCurve, PlaneSurface, SphereSurface, TorusSurface,
};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, EdgeId, VertexId};
use cadmpeg_ir::topology::{Color, Loop, LoopBoundary, LoopRing, Sense};
use cadmpeg_ir::CadIr;

use crate::csg::{ParsedCsgPrimitive, ParsedEll, ParsedTgc, ParsedTor};
use crate::csg_geom::{
    frame_from_axis, frame_from_axis_ref, pt3, v_add, v_dot, v_len, v_neg, v_norm, v_scale, v_sub,
    vec3, BrepBuilder, ANALYTIC_REL_TOL, MIN_GEOM_EPS,
};
use crate::csg_mesh::{emit_ellipsoid_tessellation, emit_tgc_tessellation};
use crate::csg_planar::{lower_arb8, lower_arbn};
use crate::ids;

/// Result of lowering a parsed CSG primitive into CADIR.
pub(crate) enum LoweredCsg {
    Brep(BodyId),
    Tessellated,
}

/// Lowers a parsed BRL-CAD v5 CSG primitive into either an exact closed
/// `BodyKind::Solid` B-rep or a watertight tessellation inside `ir`.
///
/// Returns `None` when the primitive is degenerate, empty, or unbounded so the
/// caller emits `brlcad/csg.primitive-decode-pending` honestly.
pub(crate) fn lower_csg_primitive(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    prim: &ParsedCsgPrimitive,
    ir: &mut CadIr,
) -> Result<Option<LoweredCsg>, CodecError> {
    match prim {
        ParsedCsgPrimitive::Arb8(arb) => {
            lower_arb8(ctx, obj_idx, name, color, arb, ir).map(|o| o.map(LoweredCsg::Brep))
        }
        ParsedCsgPrimitive::Arbn(arbn) => {
            lower_arbn(ctx, obj_idx, name, color, arbn, ir).map(|o| o.map(LoweredCsg::Brep))
        }
        ParsedCsgPrimitive::Ell(ell) => lower_ell(ctx, obj_idx, name, color, ell, ir),
        ParsedCsgPrimitive::Tor(tor) => {
            lower_tor(ctx, obj_idx, name, color, tor, ir).map(|o| o.map(LoweredCsg::Brep))
        }
        ParsedCsgPrimitive::Tgc(tgc) => lower_tgc(ctx, obj_idx, name, color, tgc, ir),
    }
}

// ---------------------------------------------------------------------------
// ID_SPH / ID_ELL
// ---------------------------------------------------------------------------

fn lower_ell(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    ell: &ParsedEll,
    ir: &mut CadIr,
) -> Result<Option<LoweredCsg>, CodecError> {
    let la = v_len(ell.a);
    let lb = v_len(ell.b);
    let lc = v_len(ell.c);
    if la <= MIN_GEOM_EPS || lb <= MIN_GEOM_EPS || lc <= MIN_GEOM_EPS {
        return Ok(None);
    }

    let is_sphere = ((la - lb).abs() / la) <= ANALYTIC_REL_TOL
        && ((la - lc).abs() / la) <= ANALYTIC_REL_TOL
        && v_dot(ell.a, ell.b).abs() / (la * lb) <= ANALYTIC_REL_TOL
        && v_dot(ell.a, ell.c).abs() / (la * lc) <= ANALYTIC_REL_TOL
        && v_dot(ell.b, ell.c).abs() / (lb * lc) <= ANALYTIC_REL_TOL;

    if is_sphere {
        let radius = (la + lb + lc) / 3.0;
        let Some((axis, ref_dir, _)) = frame_from_axis_ref(ell.c, ell.a) else {
            return Ok(None);
        };
        if let Some(body_id) = emit_sphere_brep(
            ctx,
            obj_idx,
            name,
            color,
            SphereSpec {
                center: ell.center,
                axis,
                ref_dir,
                radius,
            },
            ir,
        )? {
            return Ok(Some(LoweredCsg::Brep(body_id)));
        }
        return Ok(None);
    }

    emit_ellipsoid_tessellation(ctx, obj_idx, name, color, ell, ir)
        .map(|ok| ok.then_some(LoweredCsg::Tessellated))
}

#[derive(Clone, Copy)]
struct SphereSpec {
    center: [f64; 3],
    axis: [f64; 3],
    ref_dir: [f64; 3],
    radius: f64,
}

fn emit_sphere_brep(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    spec: SphereSpec,
    ir: &mut CadIr,
) -> Result<Option<BodyId>, CodecError> {
    let SphereSpec {
        center,
        axis,
        ref_dir,
        radius,
    } = spec;
    let Ok(sphere) = SphereSurface::try_new(pt3(center), vec3(axis), vec3(ref_dir), radius) else {
        return Ok(None);
    };
    let Ok(equator) = CircleCurve::try_new(pt3(center), vec3(axis), vec3(ref_dir), radius) else {
        return Ok(None);
    };
    let mut b = BrepBuilder::new(obj_idx);
    let surf_id = b.add_surface(SolvedSurfaceGeometry::Sphere(sphere));
    let eq_edge = b.add_edge_closed(SolvedCurveGeometry::Circle(equator));
    let Some(north_v) = b.add_vertex(v_add(center, v_scale(axis, radius))) else {
        return Ok(None);
    };
    let Some(south_v) = b.add_vertex(v_sub(center, v_scale(axis, radius))) else {
        return Ok(None);
    };

    // North hemisphere (v in [0, +pi/2]): equator runs u: 0 -> TAU.
    let f_north = b.alloc_face_id();
    let l_north_outer = b.alloc_loop_id();
    let Some(pc_north) = b.add_pcurve_line(surf_id.clone(), [0.0, 0.0], [1.0, 0.0], [0.0, TAU])
    else {
        return Ok(None);
    };
    let (ce_n_idx, ce_n_id) = b.add_coedge(
        l_north_outer.clone(),
        eq_edge.clone(),
        Sense::Forward,
        pc_north,
    );
    let Ok(n_ring) = LoopRing::new(vec![ce_n_id], Vec::new()) else {
        return Ok(None);
    };
    b.loops.push(Loop {
        id: l_north_outer.clone(),
        face: f_north.clone(),
        boundary: LoopBoundary::Ring(n_ring),
    });
    let l_north_pole = b.add_vertex_loop(f_north.clone(), north_v);
    b.add_face(f_north, surf_id.clone(), l_north_outer, vec![l_north_pole]);

    // South hemisphere (v in [-pi/2, 0]): equator runs u: TAU -> 0.
    let f_south = b.alloc_face_id();
    let l_south_outer = b.alloc_loop_id();
    let Some(pc_south) = b.add_pcurve_line(surf_id.clone(), [TAU, 0.0], [-1.0, 0.0], [0.0, TAU])
    else {
        return Ok(None);
    };
    let (ce_s_idx, ce_s_id) =
        b.add_coedge(l_south_outer.clone(), eq_edge, Sense::Reversed, pc_south);
    let Ok(s_ring) = LoopRing::new(vec![ce_s_id], Vec::new()) else {
        return Ok(None);
    };
    b.loops.push(Loop {
        id: l_south_outer.clone(),
        face: f_south.clone(),
        boundary: LoopBoundary::Ring(s_ring),
    });
    let l_south_pole = b.add_vertex_loop(f_south.clone(), south_v);
    b.add_face(f_south, surf_id, l_south_outer, vec![l_south_pole]);

    b.pair_coedges(ce_n_idx, ce_s_idx);
    b.finish(ctx, name, color, ir).map(Some)
}

// ---------------------------------------------------------------------------
// ID_TOR (2x2 exact analytic TorusSurface patch grid: zero seams, zero poles)
// ---------------------------------------------------------------------------

fn lower_tor(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    tor: &ParsedTor,
    ir: &mut CadIr,
) -> Result<Option<BodyId>, CodecError> {
    let Some((axis, ref_dir, trans)) = frame_from_axis(tor.normal) else {
        return Ok(None);
    };
    let big_r = tor.major_radius;
    let small_r = tor.minor_radius;
    let Ok(torus) =
        TorusSurface::try_new(pt3(tor.center), vec3(axis), vec3(ref_dir), big_r, small_r)
    else {
        return Ok(None);
    };

    let mut b = BrepBuilder::new(obj_idx);
    let surf_id = b.add_surface(SolvedSurfaceGeometry::Torus(torus));

    // 4 vertices at (iu * PI, iv * PI) for iu, iv in {0, 1}.
    let mut grid_v: [[VertexId; 2]; 2] = [
        [ids::brep_vertex(obj_idx, 0), ids::brep_vertex(obj_idx, 0)],
        [ids::brep_vertex(obj_idx, 0), ids::brep_vertex(obj_idx, 0)],
    ];
    for (iu, col) in grid_v.iter_mut().enumerate() {
        let cu = if iu == 0 { 1.0 } else { -1.0 };
        for (iv, slot) in col.iter_mut().enumerate() {
            let cv = if iv == 0 { 1.0 } else { -1.0 };
            let ring_r = big_r + small_r * cv;
            let pos = v_add(tor.center, v_scale(ref_dir, ring_r * cu));
            let Some(vid) = b.add_vertex(pos) else {
                return Ok(None);
            };
            *slot = vid;
        }
    }

    // 4 horizontal semicircle edges (constant v = iv * PI, u: iu*PI -> (iu+1)*PI).
    let mut h_edges: [[EdgeId; 2]; 2] = [
        [ids::brep_edge(obj_idx, 0), ids::brep_edge(obj_idx, 0)],
        [ids::brep_edge(obj_idx, 0), ids::brep_edge(obj_idx, 0)],
    ];
    for iv in 0..2_usize {
        let cv = if iv == 0 { 1.0 } else { -1.0 };
        let ring_r = big_r + small_r * cv;
        for iu in 0..2_usize {
            let next_u = usize::from(iu == 0);
            let start_ref = if iu == 0 { ref_dir } else { v_neg(ref_dir) };
            let Ok(circ) =
                CircleCurve::try_new(pt3(tor.center), vec3(axis), vec3(start_ref), ring_r)
            else {
                return Ok(None);
            };
            let Some(eid) = b.add_edge_bounded(
                SolvedCurveGeometry::Circle(circ),
                [0.0, PI],
                grid_v[iu][iv].clone(),
                grid_v[next_u][iv].clone(),
            ) else {
                return Ok(None);
            };
            h_edges[iu][iv] = eid;
        }
    }

    // 4 vertical semicircle edges (constant u = iu * PI, v: iv*PI -> (iv+1)*PI).
    let mut v_edges: [[EdgeId; 2]; 2] = [
        [ids::brep_edge(obj_idx, 0), ids::brep_edge(obj_idx, 0)],
        [ids::brep_edge(obj_idx, 0), ids::brep_edge(obj_idx, 0)],
    ];
    for iu in 0..2_usize {
        let (u_rad, u_tan) = if iu == 0 {
            (ref_dir, trans)
        } else {
            (v_neg(ref_dir), v_neg(trans))
        };
        let tube_center = v_add(tor.center, v_scale(u_rad, big_r));
        let circ_axis = v_neg(u_tan);
        for iv in 0..2_usize {
            let next_v = usize::from(iv == 0);
            let start_rad = if iv == 0 { u_rad } else { v_neg(u_rad) };
            let Ok(circ) =
                CircleCurve::try_new(pt3(tube_center), vec3(circ_axis), vec3(start_rad), small_r)
            else {
                return Ok(None);
            };
            let Some(eid) = b.add_edge_bounded(
                SolvedCurveGeometry::Circle(circ),
                [0.0, PI],
                grid_v[iu][iv].clone(),
                grid_v[iu][next_v].clone(),
            ) else {
                return Ok(None);
            };
            v_edges[iu][iv] = eid;
        }
    }

    // Track the two coedges per edge: (fwd_idx, rev_idx).
    let mut h_coedges = [[(0_usize, 0_usize); 2]; 2];
    let mut v_coedges = [[(0_usize, 0_usize); 2]; 2];

    for iu in 0..2_usize {
        let u0 = if iu == 0 { 0.0 } else { PI };
        let u1 = if iu == 0 { PI } else { TAU };
        let next_u = usize::from(iu == 0);
        for iv in 0..2_usize {
            let v0 = if iv == 0 { 0.0 } else { PI };
            let v1 = if iv == 0 { PI } else { TAU };
            let next_v = usize::from(iv == 0);

            let fid = b.alloc_face_id();
            let lid = b.alloc_loop_id();

            // Bottom: u: u0 -> u1 at v = v0 (Forward).
            let Some(pc_b) = b.add_pcurve_line(surf_id.clone(), [u0, v0], [1.0, 0.0], [0.0, PI])
            else {
                return Ok(None);
            };
            let (cb, cb_id) =
                b.add_coedge(lid.clone(), h_edges[iu][iv].clone(), Sense::Forward, pc_b);
            h_coedges[iu][iv].0 = cb;

            // Right: v: v0 -> v1 at u = u1 (Forward).
            let Some(pc_r) = b.add_pcurve_line(surf_id.clone(), [u1, v0], [0.0, 1.0], [0.0, PI])
            else {
                return Ok(None);
            };
            let (cr, cr_id) = b.add_coedge(
                lid.clone(),
                v_edges[next_u][iv].clone(),
                Sense::Forward,
                pc_r,
            );
            v_coedges[next_u][iv].0 = cr;

            // Top: u: u1 -> u0 at v = v1 (Reversed).
            let Some(pc_t) = b.add_pcurve_line(surf_id.clone(), [u1, v1], [-1.0, 0.0], [0.0, PI])
            else {
                return Ok(None);
            };
            let (ct, ct_id) = b.add_coedge(
                lid.clone(),
                h_edges[iu][next_v].clone(),
                Sense::Reversed,
                pc_t,
            );
            h_coedges[iu][next_v].1 = ct;

            // Left: v: v1 -> v0 at u = u0 (Reversed).
            let Some(pc_l) = b.add_pcurve_line(surf_id.clone(), [u0, v1], [0.0, -1.0], [0.0, PI])
            else {
                return Ok(None);
            };
            let (cl, cl_id) =
                b.add_coedge(lid.clone(), v_edges[iu][iv].clone(), Sense::Reversed, pc_l);
            v_coedges[iu][iv].1 = cl;

            let Ok(ring) = LoopRing::new(vec![cb_id, cr_id, ct_id, cl_id], Vec::new()) else {
                return Ok(None);
            };
            b.loops.push(Loop {
                id: lid.clone(),
                face: fid.clone(),
                boundary: LoopBoundary::Ring(ring),
            });
            b.add_face(fid, surf_id.clone(), lid, Vec::new());
        }
    }

    for iu in 0..2_usize {
        for iv in 0..2_usize {
            b.pair_coedges(h_coedges[iu][iv].0, h_coedges[iu][iv].1);
            b.pair_coedges(v_coedges[iu][iv].0, v_coedges[iu][iv].1);
        }
    }

    b.finish(ctx, name, color, ir).map(Some)
}

// ---------------------------------------------------------------------------
// ID_TGC / ID_REC (exact CylinderSurface / ConeSurface + tessellation fallback)
// ---------------------------------------------------------------------------

fn lower_tgc(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    tgc: &ParsedTgc,
    ir: &mut CadIr,
) -> Result<Option<LoweredCsg>, CodecError> {
    let h_len = v_len(tgc.height);
    let la = v_len(tgc.a);
    let lb = v_len(tgc.b);
    let lc = v_len(tgc.c);
    let ld = v_len(tgc.d);
    if h_len <= MIN_GEOM_EPS || (la <= MIN_GEOM_EPS && lc <= MIN_GEOM_EPS) {
        return Ok(None);
    }

    let r_base_max = la.max(lb);
    let r_top_max = lc.max(ld);
    let is_right_circular = if r_base_max > MIN_GEOM_EPS && r_top_max > MIN_GEOM_EPS {
        let base_circ = ((la - lb).abs() / r_base_max) <= ANALYTIC_REL_TOL
            && v_dot(tgc.a, tgc.b).abs() / (la * lb) <= ANALYTIC_REL_TOL
            && v_dot(tgc.a, tgc.height).abs() / (la * h_len) <= ANALYTIC_REL_TOL
            && v_dot(tgc.b, tgc.height).abs() / (lb * h_len) <= ANALYTIC_REL_TOL;
        let top_circ = ((lc - ld).abs() / r_top_max) <= ANALYTIC_REL_TOL
            && v_dot(tgc.c, tgc.d).abs() / (lc * ld) <= ANALYTIC_REL_TOL
            && v_dot(tgc.c, tgc.height).abs() / (lc * h_len) <= ANALYTIC_REL_TOL
            && v_dot(tgc.d, tgc.height).abs() / (ld * h_len) <= ANALYTIC_REL_TOL;
        base_circ && top_circ
    } else if r_base_max > MIN_GEOM_EPS {
        ((la - lb).abs() / r_base_max) <= ANALYTIC_REL_TOL
            && v_dot(tgc.a, tgc.b).abs() / (la * lb) <= ANALYTIC_REL_TOL
            && v_dot(tgc.a, tgc.height).abs() / (la * h_len) <= ANALYTIC_REL_TOL
            && v_dot(tgc.b, tgc.height).abs() / (lb * h_len) <= ANALYTIC_REL_TOL
    } else {
        ((lc - ld).abs() / r_top_max) <= ANALYTIC_REL_TOL
            && v_dot(tgc.c, tgc.d).abs() / (lc * ld) <= ANALYTIC_REL_TOL
            && v_dot(tgc.c, tgc.height).abs() / (lc * h_len) <= ANALYTIC_REL_TOL
            && v_dot(tgc.d, tgc.height).abs() / (ld * h_len) <= ANALYTIC_REL_TOL
    };

    if is_right_circular {
        let r_base = if r_base_max > MIN_GEOM_EPS {
            (la + lb) * 0.5
        } else {
            0.0
        };
        let r_top = if r_top_max > MIN_GEOM_EPS {
            (lc + ld) * 0.5
        } else {
            0.0
        };
        let ref_hint = if la > MIN_GEOM_EPS { tgc.a } else { tgc.c };
        if let Some((axis, ref_dir, _)) = frame_from_axis_ref(tgc.height, ref_hint) {
            let max_r = r_base.max(r_top);
            if r_base > MIN_GEOM_EPS && (r_base - r_top).abs() / max_r <= ANALYTIC_REL_TOL {
                let r = (r_base + r_top) * 0.5;
                if let Some(body_id) = emit_cylinder_or_frustum_brep(
                    ctx,
                    obj_idx,
                    name,
                    color,
                    CylFrustumSpec {
                        origin: tgc.base,
                        axis,
                        ref_dir,
                        height: h_len,
                        r0: r,
                        r1: r,
                    },
                    ir,
                )? {
                    return Ok(Some(LoweredCsg::Brep(body_id)));
                }
            } else if r_base > MIN_GEOM_EPS && r_top > MIN_GEOM_EPS {
                // Flip when r_top < r_base so ConeSurface.half_angle is in (0, pi/2).
                let (origin, c_axis, r0, r1) = if r_top > r_base {
                    (tgc.base, axis, r_base, r_top)
                } else {
                    (v_add(tgc.base, tgc.height), v_neg(axis), r_top, r_base)
                };
                if let Some(body_id) = emit_cylinder_or_frustum_brep(
                    ctx,
                    obj_idx,
                    name,
                    color,
                    CylFrustumSpec {
                        origin,
                        axis: c_axis,
                        ref_dir,
                        height: h_len,
                        r0,
                        r1,
                    },
                    ir,
                )? {
                    return Ok(Some(LoweredCsg::Brep(body_id)));
                }
            } else {
                // Pointed cone: put apex at v = 0 so half_angle is in (0, pi/2).
                let (apex, c_axis, r_cap) = if r_base <= MIN_GEOM_EPS {
                    (tgc.base, axis, r_top)
                } else {
                    (v_add(tgc.base, tgc.height), v_neg(axis), r_base)
                };
                if let Some(body_id) = emit_pointed_cone_brep(
                    ctx,
                    obj_idx,
                    name,
                    color,
                    PointedConeSpec {
                        apex,
                        axis: c_axis,
                        ref_dir,
                        height: h_len,
                        r_cap,
                    },
                    ir,
                )? {
                    return Ok(Some(LoweredCsg::Brep(body_id)));
                }
            }
        }
    }

    emit_tgc_tessellation(ctx, obj_idx, name, color, tgc, ir)
        .map(|ok| ok.then_some(LoweredCsg::Tessellated))
}

#[derive(Clone, Copy)]
struct CylFrustumSpec {
    origin: [f64; 3],
    axis: [f64; 3],
    ref_dir: [f64; 3],
    height: f64,
    r0: f64,
    r1: f64,
}

fn emit_cylinder_or_frustum_brep(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    spec: CylFrustumSpec,
    ir: &mut CadIr,
) -> Result<Option<BodyId>, CodecError> {
    let CylFrustumSpec {
        origin,
        axis,
        ref_dir,
        height,
        r0,
        r1,
    } = spec;
    let is_cyl = (r0 - r1).abs() <= MIN_GEOM_EPS;
    let side_geom = if is_cyl {
        let Ok(cyl) = CylinderSurface::try_new(pt3(origin), vec3(axis), vec3(ref_dir), r0) else {
            return Ok(None);
        };
        SolvedSurfaceGeometry::Cylinder(cyl)
    } else {
        let half_angle = (r1 - r0).atan2(height);
        if half_angle <= 0.0 || half_angle >= FRAC_PI_2 {
            return Ok(None);
        }
        let Ok(cone) =
            ConeSurface::try_new(pt3(origin), vec3(axis), vec3(ref_dir), r0, 1.0, half_angle)
        else {
            return Ok(None);
        };
        SolvedSurfaceGeometry::Cone(cone)
    };

    let top_center = v_add(origin, v_scale(axis, height));
    let Ok(bot_plane) = PlaneSurface::try_new(pt3(origin), vec3(v_neg(axis)), vec3(ref_dir)) else {
        return Ok(None);
    };
    let Ok(top_plane) = PlaneSurface::try_new(pt3(top_center), vec3(axis), vec3(ref_dir)) else {
        return Ok(None);
    };

    let mut b = BrepBuilder::new(obj_idx);
    let side_surf = b.add_surface(side_geom);
    let bot_surf = b.add_surface(SolvedSurfaceGeometry::Plane(bot_plane));
    let top_surf = b.add_surface(SolvedSurfaceGeometry::Plane(top_plane));

    let Some(vb0) = b.add_vertex(v_add(origin, v_scale(ref_dir, r0))) else {
        return Ok(None);
    };
    let Some(vb1) = b.add_vertex(v_sub(origin, v_scale(ref_dir, r0))) else {
        return Ok(None);
    };
    let Some(vt0) = b.add_vertex(v_add(top_center, v_scale(ref_dir, r1))) else {
        return Ok(None);
    };
    let Some(vt1) = b.add_vertex(v_sub(top_center, v_scale(ref_dir, r1))) else {
        return Ok(None);
    };

    // 2 bottom semicircle edges, 2 top semicircle edges, 2 slant/vertical lines.
    let Ok(cb0) = CircleCurve::try_new(pt3(origin), vec3(axis), vec3(ref_dir), r0) else {
        return Ok(None);
    };
    let Ok(cb1) = CircleCurve::try_new(pt3(origin), vec3(axis), vec3(v_neg(ref_dir)), r0) else {
        return Ok(None);
    };
    let Ok(ct0) = CircleCurve::try_new(pt3(top_center), vec3(axis), vec3(ref_dir), r1) else {
        return Ok(None);
    };
    let Ok(ct1) = CircleCurve::try_new(pt3(top_center), vec3(axis), vec3(v_neg(ref_dir)), r1)
    else {
        return Ok(None);
    };

    let Some(eb0) = b.add_edge_bounded(
        SolvedCurveGeometry::Circle(cb0),
        [0.0, PI],
        vb0.clone(),
        vb1.clone(),
    ) else {
        return Ok(None);
    };
    let Some(eb1) = b.add_edge_bounded(
        SolvedCurveGeometry::Circle(cb1),
        [0.0, PI],
        vb1.clone(),
        vb0.clone(),
    ) else {
        return Ok(None);
    };
    let Some(et0) = b.add_edge_bounded(
        SolvedCurveGeometry::Circle(ct0),
        [0.0, PI],
        vt0.clone(),
        vt1.clone(),
    ) else {
        return Ok(None);
    };
    let Some(et1) = b.add_edge_bounded(
        SolvedCurveGeometry::Circle(ct1),
        [0.0, PI],
        vt1.clone(),
        vt0.clone(),
    ) else {
        return Ok(None);
    };

    let p_b0 = v_add(origin, v_scale(ref_dir, r0));
    let p_t0 = v_add(top_center, v_scale(ref_dir, r1));
    let p_b1 = v_sub(origin, v_scale(ref_dir, r0));
    let p_t1 = v_sub(top_center, v_scale(ref_dir, r1));
    let d0 = v_sub(p_t0, p_b0);
    let d1 = v_sub(p_t1, p_b1);
    let slant_len = v_len(d0);
    let (Some(dir0), Some(dir1)) = (v_norm(d0), v_norm(d1)) else {
        return Ok(None);
    };
    let Ok(l0) = LineCurve::try_new(pt3(p_b0), vec3(dir0)) else {
        return Ok(None);
    };
    let Ok(l1) = LineCurve::try_new(pt3(p_b1), vec3(dir1)) else {
        return Ok(None);
    };
    let Some(el0) = b.add_edge_bounded(SolvedCurveGeometry::Line(l0), [0.0, slant_len], vb0, vt0)
    else {
        return Ok(None);
    };
    let Some(el1) = b.add_edge_bounded(SolvedCurveGeometry::Line(l1), [0.0, slant_len], vb1, vt1)
    else {
        return Ok(None);
    };

    // Side face 0: u in [0, PI], v in [0, height].
    let f_s0 = b.alloc_face_id();
    let l_s0 = b.alloc_loop_id();
    let Some(pc_s0_b) = b.add_pcurve_line(side_surf.clone(), [0.0, 0.0], [1.0, 0.0], [0.0, PI])
    else {
        return Ok(None);
    };
    let Some(pc_s0_r) = b.add_pcurve_line(side_surf.clone(), [PI, 0.0], [0.0, 1.0], [0.0, height])
    else {
        return Ok(None);
    };
    let Some(pc_s0_t) = b.add_pcurve_line(side_surf.clone(), [PI, height], [-1.0, 0.0], [0.0, PI])
    else {
        return Ok(None);
    };
    let Some(pc_s0_l) =
        b.add_pcurve_line(side_surf.clone(), [0.0, height], [0.0, -1.0], [0.0, height])
    else {
        return Ok(None);
    };
    let (s0b, s0b_id) = b.add_coedge(l_s0.clone(), eb0.clone(), Sense::Forward, pc_s0_b);
    let (s0r, s0r_id) = b.add_coedge(l_s0.clone(), el1.clone(), Sense::Forward, pc_s0_r);
    let (s0t, s0t_id) = b.add_coedge(l_s0.clone(), et0.clone(), Sense::Reversed, pc_s0_t);
    let (s0l, s0l_id) = b.add_coedge(l_s0.clone(), el0.clone(), Sense::Reversed, pc_s0_l);
    let Some(l_s0) = b.add_ring_loop(f_s0.clone(), vec![s0b_id, s0r_id, s0t_id, s0l_id]) else {
        return Ok(None);
    };
    b.add_face(f_s0, side_surf.clone(), l_s0, Vec::new());

    // Side face 1: u in [PI, TAU], v in [0, height].
    let f_s1 = b.alloc_face_id();
    let l_s1 = b.alloc_loop_id();
    let Some(pc_s1_b) = b.add_pcurve_line(side_surf.clone(), [PI, 0.0], [1.0, 0.0], [0.0, PI])
    else {
        return Ok(None);
    };
    let Some(pc_s1_r) = b.add_pcurve_line(side_surf.clone(), [TAU, 0.0], [0.0, 1.0], [0.0, height])
    else {
        return Ok(None);
    };
    let Some(pc_s1_t) = b.add_pcurve_line(side_surf.clone(), [TAU, height], [-1.0, 0.0], [0.0, PI])
    else {
        return Ok(None);
    };
    let Some(pc_s1_l) =
        b.add_pcurve_line(side_surf.clone(), [PI, height], [0.0, -1.0], [0.0, height])
    else {
        return Ok(None);
    };
    let (s1b, s1b_id) = b.add_coedge(l_s1.clone(), eb1.clone(), Sense::Forward, pc_s1_b);
    let (s1r, s1r_id) = b.add_coedge(l_s1.clone(), el0, Sense::Forward, pc_s1_r);
    let (s1t, s1t_id) = b.add_coedge(l_s1.clone(), et1.clone(), Sense::Reversed, pc_s1_t);
    let (s1l, s1l_id) = b.add_coedge(l_s1.clone(), el1, Sense::Reversed, pc_s1_l);
    let Some(l_s1) = b.add_ring_loop(f_s1.clone(), vec![s1b_id, s1r_id, s1t_id, s1l_id]) else {
        return Ok(None);
    };
    b.add_face(f_s1, side_surf, l_s1, Vec::new());

    // Bottom cap (normal = -axis): sees eb0 and eb1 in reversed order.
    // bot_plane frame: axis = -Z, u_axis = +X, v_axis = (-Z) x (+X) = -Y.
    // Reversed eb0 traverses u: PI -> 0: t in [0, PI] -> (-r0 cos t, -r0 sin t).
    // Reversed eb1 traverses u: 2PI -> PI: t in [0, PI] -> (+r0 cos t, +r0 sin t).
    let f_bot = b.alloc_face_id();
    let l_bot = b.alloc_loop_id();
    let Some(pc_b0_use) = b.add_pcurve_circle(bot_surf.clone(), [-1.0, 0.0], [0.0, -1.0], r0)
    else {
        return Ok(None);
    };
    let Some(pc_b1_use) = b.add_pcurve_circle(bot_surf.clone(), [1.0, 0.0], [0.0, 1.0], r0) else {
        return Ok(None);
    };
    let (bb0, bb0_id) = b.add_coedge(l_bot.clone(), eb0, Sense::Reversed, pc_b0_use);
    let (bb1, bb1_id) = b.add_coedge(l_bot.clone(), eb1, Sense::Reversed, pc_b1_use);
    let Some(l_bot) = b.add_ring_loop(f_bot.clone(), vec![bb1_id, bb0_id]) else {
        return Ok(None);
    };
    b.add_face(f_bot, bot_surf, l_bot, Vec::new());

    // Top cap (normal = +axis, u_axis = +X, v_axis = +Y): sees et0 and et1 forward.
    let f_top = b.alloc_face_id();
    let l_top = b.alloc_loop_id();
    let Some(pc_t0_use) = b.add_pcurve_circle(top_surf.clone(), [1.0, 0.0], [0.0, 1.0], r1) else {
        return Ok(None);
    };
    let Some(pc_t1_use) = b.add_pcurve_circle(top_surf.clone(), [-1.0, 0.0], [0.0, -1.0], r1)
    else {
        return Ok(None);
    };
    let (tt0, tt0_id) = b.add_coedge(l_top.clone(), et0, Sense::Forward, pc_t0_use);
    let (tt1, tt1_id) = b.add_coedge(l_top.clone(), et1, Sense::Forward, pc_t1_use);
    let Some(l_top) = b.add_ring_loop(f_top.clone(), vec![tt0_id, tt1_id]) else {
        return Ok(None);
    };
    b.add_face(f_top, top_surf, l_top, Vec::new());

    // Exact involutive radial_next pairing across all 6 edges.
    b.pair_coedges(s0b, bb0);
    b.pair_coedges(s1b, bb1);
    b.pair_coedges(s0t, tt0);
    b.pair_coedges(s1t, tt1);
    b.pair_coedges(s0l, s1r);
    b.pair_coedges(s0r, s1l);

    b.finish(ctx, name, color, ir).map(Some)
}

#[derive(Clone, Copy)]
struct PointedConeSpec {
    apex: [f64; 3],
    axis: [f64; 3],
    ref_dir: [f64; 3],
    height: f64,
    r_cap: f64,
}

fn emit_pointed_cone_brep(
    ctx: &DecodeContext<'_>,
    obj_idx: usize,
    name: &str,
    color: Option<Color>,
    spec: PointedConeSpec,
    ir: &mut CadIr,
) -> Result<Option<BodyId>, CodecError> {
    let PointedConeSpec {
        apex,
        axis,
        ref_dir,
        height,
        r_cap,
    } = spec;
    let half_angle = r_cap.atan2(height);
    if half_angle <= 0.0 || half_angle >= FRAC_PI_2 {
        return Ok(None);
    }
    let Ok(cone) = ConeSurface::try_new(pt3(apex), vec3(axis), vec3(ref_dir), 0.0, 1.0, half_angle)
    else {
        return Ok(None);
    };
    let cap_center = v_add(apex, v_scale(axis, height));
    let Ok(cap_plane) = PlaneSurface::try_new(pt3(cap_center), vec3(axis), vec3(ref_dir)) else {
        return Ok(None);
    };

    let mut b = BrepBuilder::new(obj_idx);
    let cone_surf = b.add_surface(SolvedSurfaceGeometry::Cone(cone));
    let cap_surf = b.add_surface(SolvedSurfaceGeometry::Plane(cap_plane));

    let p0 = v_add(cap_center, v_scale(ref_dir, r_cap));
    let p1 = v_sub(cap_center, v_scale(ref_dir, r_cap));
    let Some(v_apex) = b.add_vertex(apex) else {
        return Ok(None);
    };
    let Some(vt0) = b.add_vertex(p0) else {
        return Ok(None);
    };
    let Some(vt1) = b.add_vertex(p1) else {
        return Ok(None);
    };

    let Ok(ct0) = CircleCurve::try_new(pt3(cap_center), vec3(axis), vec3(ref_dir), r_cap) else {
        return Ok(None);
    };
    let Ok(ct1) = CircleCurve::try_new(pt3(cap_center), vec3(axis), vec3(v_neg(ref_dir)), r_cap)
    else {
        return Ok(None);
    };
    let Some(et0) = b.add_edge_bounded(
        SolvedCurveGeometry::Circle(ct0),
        [0.0, PI],
        vt0.clone(),
        vt1.clone(),
    ) else {
        return Ok(None);
    };
    let Some(et1) = b.add_edge_bounded(
        SolvedCurveGeometry::Circle(ct1),
        [0.0, PI],
        vt1.clone(),
        vt0.clone(),
    ) else {
        return Ok(None);
    };

    let d0 = v_sub(p0, apex);
    let d1 = v_sub(p1, apex);
    let slant_len = v_len(d0);
    let (Some(dir0), Some(dir1)) = (v_norm(d0), v_norm(d1)) else {
        return Ok(None);
    };
    let Ok(l0) = LineCurve::try_new(pt3(apex), vec3(dir0)) else {
        return Ok(None);
    };
    let Ok(l1) = LineCurve::try_new(pt3(apex), vec3(dir1)) else {
        return Ok(None);
    };
    let Some(el0) = b.add_edge_bounded(
        SolvedCurveGeometry::Line(l0),
        [0.0, slant_len],
        v_apex.clone(),
        vt0,
    ) else {
        return Ok(None);
    };
    let Some(el1) =
        b.add_edge_bounded(SolvedCurveGeometry::Line(l1), [0.0, slant_len], v_apex, vt1)
    else {
        return Ok(None);
    };

    // Cone face 0: u in [0, PI], v in [0, height].
    let f_s0 = b.alloc_face_id();
    let l_s0 = b.alloc_loop_id();
    let Some(pc_s0_r) = b.add_pcurve_line(cone_surf.clone(), [PI, 0.0], [0.0, 1.0], [0.0, height])
    else {
        return Ok(None);
    };
    let Some(pc_s0_t) = b.add_pcurve_line(cone_surf.clone(), [PI, height], [-1.0, 0.0], [0.0, PI])
    else {
        return Ok(None);
    };
    let Some(pc_s0_l) =
        b.add_pcurve_line(cone_surf.clone(), [0.0, height], [0.0, -1.0], [0.0, height])
    else {
        return Ok(None);
    };
    let (s0r, s0r_id) = b.add_coedge(l_s0.clone(), el1.clone(), Sense::Forward, pc_s0_r);
    let (s0t, s0t_id) = b.add_coedge(l_s0.clone(), et0.clone(), Sense::Reversed, pc_s0_t);
    let (s0l, s0l_id) = b.add_coedge(l_s0.clone(), el0.clone(), Sense::Reversed, pc_s0_l);
    let Some(l_s0) = b.add_ring_loop(f_s0.clone(), vec![s0r_id, s0t_id, s0l_id]) else {
        return Ok(None);
    };
    b.add_face(f_s0, cone_surf.clone(), l_s0, Vec::new());

    // Cone face 1: u in [PI, TAU], v in [0, height].
    let f_s1 = b.alloc_face_id();
    let l_s1 = b.alloc_loop_id();
    let Some(pc_s1_r) = b.add_pcurve_line(cone_surf.clone(), [TAU, 0.0], [0.0, 1.0], [0.0, height])
    else {
        return Ok(None);
    };
    let Some(pc_s1_t) = b.add_pcurve_line(cone_surf.clone(), [TAU, height], [-1.0, 0.0], [0.0, PI])
    else {
        return Ok(None);
    };
    let Some(pc_s1_l) =
        b.add_pcurve_line(cone_surf.clone(), [PI, height], [0.0, -1.0], [0.0, height])
    else {
        return Ok(None);
    };
    let (s1r, s1r_id) = b.add_coedge(l_s1.clone(), el0, Sense::Forward, pc_s1_r);
    let (s1t, s1t_id) = b.add_coedge(l_s1.clone(), et1.clone(), Sense::Reversed, pc_s1_t);
    let (s1l, s1l_id) = b.add_coedge(l_s1.clone(), el1, Sense::Reversed, pc_s1_l);
    let Some(l_s1) = b.add_ring_loop(f_s1.clone(), vec![s1r_id, s1t_id, s1l_id]) else {
        return Ok(None);
    };
    b.add_face(f_s1, cone_surf, l_s1, Vec::new());

    // Planar circular cap (normal = +axis).
    let f_cap = b.alloc_face_id();
    let l_cap = b.alloc_loop_id();
    let Some(pc_t0_use) = b.add_pcurve_circle(cap_surf.clone(), [1.0, 0.0], [0.0, 1.0], r_cap)
    else {
        return Ok(None);
    };
    let Some(pc_t1_use) = b.add_pcurve_circle(cap_surf.clone(), [-1.0, 0.0], [0.0, -1.0], r_cap)
    else {
        return Ok(None);
    };
    let (tt0, tt0_id) = b.add_coedge(l_cap.clone(), et0, Sense::Forward, pc_t0_use);
    let (tt1, tt1_id) = b.add_coedge(l_cap.clone(), et1, Sense::Forward, pc_t1_use);
    let Some(l_cap) = b.add_ring_loop(f_cap.clone(), vec![tt0_id, tt1_id]) else {
        return Ok(None);
    };
    b.add_face(f_cap, cap_surf, l_cap, Vec::new());

    b.pair_coedges(s0t, tt0);
    b.pair_coedges(s1t, tt1);
    b.pair_coedges(s0l, s1r);
    b.pair_coedges(s0r, s1l);

    b.finish(ctx, name, color, ir).map(Some)
}
