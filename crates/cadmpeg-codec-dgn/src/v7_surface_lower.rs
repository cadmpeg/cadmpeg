// SPDX-License-Identifier: Apache-2.0
//! Lowering of V7 ISFF parametric curves (Type 11), point strings (Type 22),
//! truncated cones (Type 23), B-spline surfaces (Type 24), and 3D surfaces /
//! solids (Types 18 and 19) into canonical `CadIr`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::{
    CircleCurve, ConeSurface, CylinderSurface, LineCurve, PlaneSurface,
};
use cadmpeg_ir::geometry::nurbs::{
    KnotVector, NurbsCurve, NurbsPoleGrid, NurbsPoles, NurbsSurface, NurbsSurfaceAxis, WeightedPole,
};
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointCloudId, PointId, RegionId,
    ShellId, SurfaceId, TessellationId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::point_cloud::PointCloud;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{FinitePoint3, NonZeroReal, ParameterInterval};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Color, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop,
    LoopBoundary, LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;

use crate::v7_elements::V7GraphicHeader;
use crate::v7_surface::{V7BSplineSurface, V7TruncatedCone};

pub(crate) const DEGENERATE_LEN_TOL: f64 = 1e-9;
pub(crate) const CIRCLE_RATIO_TOL: f64 = 1e-6;
pub(crate) const PLANAR_TOL_MM: f64 = 1e-3;
const MATRIX_DET_TOL: f64 = 1e-12;
/// Maximum B-spline degree accepted during surface lowering.
// resource-cap: MAX_SURF_DEGREE_USIZE = 1
const MAX_SURF_DEGREE_USIZE: usize = 16;

/// Minimal callback surface supplied by `v7_lower::Lowerer` to avoid circular imports.
pub(crate) struct SurfaceLowerEnv<'a, 'b, 'ctx> {
    pub(crate) ctx: &'a DecodeContext<'ctx>,
    pub(crate) ir: &'a mut CadIr,
    pub(crate) alloc_seq: &'b mut dyn FnMut() -> Result<u64, CodecError>,
    pub(crate) point_mm: &'b dyn Fn([f64; 3]) -> [f64; 3],
    pub(crate) vec_to_local: &'b dyn Fn([f64; 3]) -> [f64; 3],
    pub(crate) length_mm: &'b dyn Fn(f64) -> f64,
    pub(crate) rgb: [u8; 3],
}

/// Outcome returned from lowering one Wave 2 V7 element.
#[derive(Debug, Default)]
pub(crate) struct SurfaceLowerOutcome {
    pub(crate) bodies: usize,
    pub(crate) point_clouds: usize,
    pub(crate) tessellations: usize,
    pub(crate) failures: usize,
    pub(crate) pending_notes: Vec<String>,
    pub(crate) body_ids: Vec<BodyId>,
    pub(crate) point_cloud_ids: Vec<PointCloudId>,
    pub(crate) tessellation_ids: Vec<TessellationId>,
}

/// Lowers an ISFF Type 11 Overhauser / Catmull-Rom parametric curve into a
/// connected wire body of exact cubic Bézier `NurbsCurve` spans.
pub(crate) fn lower_parametric_curve(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    header: &V7GraphicHeader,
    vertices_uor: &[[f64; 3]],
) -> Result<SurfaceLowerOutcome, CodecError> {
    let mut out = SurfaceLowerOutcome::default();
    if vertices_uor.len() < 4 {
        out.failures = 1;
        return Ok(out);
    }
    let pts: Vec<[f64; 3]> = vertices_uor.iter().map(|&p| (env.point_mm)(p)).collect();
    let span_count = match pts.len().checked_sub(3) {
        Some(n) if n > 0 => n,
        _ => {
            out.failures = 1;
            return Ok(out);
        }
    };

    let mut edges = Vec::with_capacity(span_count);
    let mut prev_end_v: Option<(VertexId, [f64; 3])> = None;
    let cubic_knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];

    for k in 1..=span_count {
        let Some(p_prev) = k.checked_sub(1).and_then(|idx| pts.get(idx)).copied() else {
            continue;
        };
        let Some(p0) = pts.get(k).copied() else {
            continue;
        };
        let Some(p1) = pts.get(k.checked_add(1).unwrap_or(k)).copied() else {
            continue;
        };
        let Some(p_next) = pts.get(k.checked_add(2).unwrap_or(k)).copied() else {
            continue;
        };
        let seg_len = vec_norm(sub(p1, p0));
        if seg_len <= DEGENERATE_LEN_TOL
            && vec_norm(sub(p1, p_prev)) <= DEGENERATE_LEN_TOL
            && vec_norm(sub(p_next, p0)) <= DEGENERATE_LEN_TOL
        {
            continue;
        }
        // Uniform Catmull-Rom / Overhauser span converted identically to cubic Bézier.
        let b0 = p0;
        let b1 = add(p0, scale_vec(sub(p1, p_prev), 1.0 / 6.0));
        let b2 = sub(p1, scale_vec(sub(p_next, p0), 1.0 / 6.0));
        let b3 = p1;

        let poles = [b0, b1, b2, b3];
        let mut finite_poles = Vec::with_capacity(4);
        let mut all_finite = true;
        for pt in poles {
            if let Some(fp) = FinitePoint3::new(pt3(pt)) {
                finite_poles.push(fp);
            } else {
                all_finite = false;
                break;
            }
        }
        if !all_finite {
            out.failures = 1;
            continue;
        }
        let Ok(knots) = KnotVector::new(cubic_knots.clone()) else {
            out.failures = 1;
            continue;
        };
        let Ok(nurbs) = NurbsCurve::new(
            3,
            knots,
            NurbsPoles::Polynomial {
                points: finite_poles,
            },
            false,
        ) else {
            out.failures = 1;
            continue;
        };
        let Ok(range) = ParameterInterval::new([0.0, 1.0]) else {
            out.failures = 1;
            continue;
        };
        let v0 = match &prev_end_v {
            Some((vid, pos)) if vec_norm(sub(b0, *pos)) <= DEGENERATE_LEN_TOL => vid.clone(),
            _ => alloc_vertex(env, b0)?,
        };
        let v1 = if vec_norm(sub(b3, b0)) <= DEGENERATE_LEN_TOL {
            v0.clone()
        } else {
            alloc_vertex(env, b3)?
        };
        prev_end_v = Some((v1.clone(), b3));
        let eid = push_curve_edge(
            env,
            SolvedCurveGeometry::Nurbs(nurbs),
            Some(range),
            Some(EdgeEnds::new(v0, v1)),
        )?;
        edges.push(eid);
    }

    if edges.is_empty() {
        return Ok(out);
    }
    let body_id = push_wire_body(env, header, "PARAMETRIC_CURVE", edges)?;
    out.body_ids.push(body_id);
    out.bodies = 1;
    Ok(out)
}

/// Lowers an ISFF Type 22 point string into a CADIR `PointCloud`.
pub(crate) fn lower_point_string(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    def_id: &cadmpeg_ir::ids::ProductDefinitionId,
    points_uor: &[[f64; 3]],
) -> Result<SurfaceLowerOutcome, CodecError> {
    let mut out = SurfaceLowerOutcome::default();
    let mut positions = Vec::with_capacity(points_uor.len());
    for &p in points_uor {
        let mm = (env.point_mm)(p);
        let fp = FinitePoint3::new(pt3(mm)).ok_or_else(|| {
            CodecError::Malformed("non-finite point string coordinate".to_owned())
        })?;
        positions.push(fp);
    }
    if positions.is_empty() {
        return Ok(out);
    }
    let seq = (env.alloc_seq)()?;
    let pc_id = PointCloudId::mint(format!("dgn:model:point-cloud#{seq}"))
        .map_err(|e| CodecError::Malformed(format!("invalid point cloud id: {e}")))?;
    let color = Color::from_rgba8(env.rgb[0], env.rgb[1], env.rgb[2], 255);
    env.ctx.charge_entities(1, "DGN V7 point string cloud")?;
    let mut cloud = PointCloud::new(pc_id.clone(), def_id.clone());
    cloud.name = NonBlankString::new("POINT_STRING".to_owned());
    cloud.color = Some(color);
    cloud.positions = positions;
    env.ir.model.point_clouds.push(cloud);
    out.point_cloud_ids.push(pc_id);
    out.point_clouds = 1;
    Ok(out)
}

/// Lowers an ISFF Type 23 truncated cone into an exact analytic cylinder,
/// frustum, or pointed cone B-rep (`BodyKind::Solid` or open `BodyKind::Sheet`).
pub(crate) fn lower_truncated_cone(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    data: &V7TruncatedCone,
) -> Result<SurfaceLowerOutcome, CodecError> {
    let mut out = SurfaceLowerOutcome::default();
    let c1 = (env.point_mm)(data.center1_uor);
    let c2 = (env.point_mm)(data.center2_uor);
    let r1 = (env.length_mm)(data.radius1_uor);
    let r2 = (env.length_mm)(data.radius2_uor);
    if !r1.is_finite() || !r2.is_finite() || r1 < 0.0 || r2 < 0.0 {
        out.failures = 1;
        return Ok(out);
    }
    let max_r = r1.max(r2);
    if max_r <= DEGENERATE_LEN_TOL {
        out.failures = 1;
        return Ok(out);
    }
    let d = sub(c2, c1);
    let height = vec_norm(d);
    if !height.is_finite() || height <= DEGENERATE_LEN_TOL {
        out.failures = 1;
        return Ok(out);
    }
    // ConeSurface requires radius increasing along +axis (r_top >= r_bot).
    let (origin, axis, r0, r1_hi) = if r2 < r1 {
        (c2, scale_vec(d, -1.0 / height), r2, r1)
    } else {
        (c1, scale_vec(d, 1.0 / height), r1, r2)
    };
    let hint_x = (env.vec_to_local)(col(data.frame, 0));
    let ref_dir = ortho_ref_dir(axis, hint_x);
    let body_kind = if data.is_surface {
        BodyKind::Sheet
    } else {
        BodyKind::Solid
    };
    let label = if (r1_hi - r0).abs() <= CIRCLE_RATIO_TOL * max_r {
        "CYLINDER"
    } else if r0 <= DEGENERATE_LEN_TOL {
        "CONE"
    } else {
        "TRUNCATED_CONE"
    };
    let spec = ConeBrepSpec {
        origin,
        axis,
        ref_dir,
        height,
        r0,
        r1: r1_hi,
        closed: !data.is_surface,
        label,
        kind: body_kind,
    };
    if let Some(body_id) = emit_cone_or_cylinder_brep(env, &spec)? {
        out.body_ids.push(body_id);
        out.bodies = 1;
    } else {
        out.failures = 1;
    }
    Ok(out)
}

/// Lowers an ISFF Type 24 B-spline surface into an exact `NurbsSurface` `BodyKind::Sheet`.
///
/// When Type 25 trim boundaries were declared or attached, the untrimmed surface is
/// still lowered and an explicit `pending_notes` entry is returned so no trim loss is silent.
pub(crate) fn lower_bspline_surface(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    data: &V7BSplineSurface,
) -> Result<SurfaceLowerOutcome, CodecError> {
    let mut out = SurfaceLowerOutcome::default();
    if let Some(num_bounds) = data.trim_boundaries {
        let count_msg = if num_bounds > 0 {
            format!("{num_bounds} declared")
        } else {
            "attached".to_owned()
        };
        out.pending_notes.push(format!(
            "V7 Type 24 B-spline surface lowered untrimmed; {count_msg} Type 25 trim boundary(ies) were not applied"
        ));
    }

    let u_deg = match usize::from(data.u_order).checked_sub(1) {
        Some(d) if d > 0 && d <= MAX_SURF_DEGREE_USIZE => d,
        _ => {
            out.failures = 1;
            return Ok(out);
        }
    };
    let v_deg = match usize::from(data.v_order).checked_sub(1) {
        Some(d) if d > 0 && d <= MAX_SURF_DEGREE_USIZE => d,
        _ => {
            out.failures = 1;
            return Ok(out);
        }
    };
    let nu = data.num_poles_u;
    let nv = data.num_poles_v;
    if nu <= u_deg || nv <= v_deg {
        out.failures = 1;
        return Ok(out);
    }
    let (Some(u_full_len), Some(v_full_len)) = (
        nu.checked_add(usize::from(data.u_order)),
        nv.checked_add(usize::from(data.v_order)),
    ) else {
        out.failures = 1;
        return Ok(out);
    };
    let Some(u_knots_vec) = build_knot_vector(
        nu,
        usize::from(data.u_order),
        u_full_len,
        data.u_knots.as_deref(),
    ) else {
        out.failures = 1;
        return Ok(out);
    };
    let Some(v_knots_vec) = build_knot_vector(
        nv,
        usize::from(data.v_order),
        v_full_len,
        data.v_knots.as_deref(),
    ) else {
        out.failures = 1;
        return Ok(out);
    };

    let mut mm_rows = Vec::with_capacity(nu);
    let mut fp_rows = Vec::with_capacity(nu);
    for row in &data.poles_uor {
        let mut mm_row = Vec::with_capacity(nv);
        let mut fp_row = Vec::with_capacity(nv);
        for &p in row {
            let mm = (env.point_mm)(p);
            let Some(fp) = FinitePoint3::new(pt3(mm)) else {
                out.failures = 1;
                return Ok(out);
            };
            mm_row.push(mm);
            fp_row.push(fp);
        }
        mm_rows.push(mm_row);
        fp_rows.push(fp_row);
    }

    let pole_grid = if data.rational {
        let Some(weight_rows) = &data.weights else {
            out.failures = 1;
            return Ok(out);
        };
        let mut w_rows = Vec::with_capacity(nu);
        for (fp_row, w_row) in fp_rows.into_iter().zip(weight_rows.iter()) {
            if fp_row.len() != w_row.len() {
                out.failures = 1;
                return Ok(out);
            }
            let mut out_row = Vec::with_capacity(nv);
            for (fp, &w) in fp_row.into_iter().zip(w_row.iter()) {
                let Some(nz) = NonZeroReal::new(w).filter(|_| w > 0.0) else {
                    out.failures = 1;
                    return Ok(out);
                };
                out_row.push(WeightedPole {
                    point: fp,
                    weight: nz,
                });
            }
            w_rows.push(out_row);
        }
        NurbsPoleGrid::Rational { rows: w_rows }
    } else {
        NurbsPoleGrid::Polynomial { rows: fp_rows }
    };

    let (Ok(u_deg_u32), Ok(v_deg_u32)) = (u32::try_from(u_deg), u32::try_from(v_deg)) else {
        out.failures = 1;
        return Ok(out);
    };
    let (Ok(u_kv), Ok(v_kv)) = (
        KnotVector::new(u_knots_vec.clone()),
        KnotVector::new(v_knots_vec.clone()),
    ) else {
        out.failures = 1;
        return Ok(out);
    };
    let Ok(nurbs_surf) = NurbsSurface::new(
        NurbsSurfaceAxis::new(u_deg_u32, u_kv, data.u_closed),
        NurbsSurfaceAxis::new(v_deg_u32, v_kv, data.v_closed),
        pole_grid,
        false,
    ) else {
        out.failures = 1;
        return Ok(out);
    };

    let u0 = u_knots_vec[u_deg];
    let u1 = u_knots_vec[nu];
    let v0 = v_knots_vec[v_deg];
    let v1 = v_knots_vec[nv];
    if u1 <= u0 || v1 <= v0 {
        out.failures = 1;
        return Ok(out);
    }

    let weights_ref = data.weights.as_deref();
    // Build exact 1D boundary iso-curves in homogeneous form (handles both clamped and unclamped).
    let bot_curve_data = extract_iso_u(v_deg, &v_knots_vec, &mm_rows, weights_ref, v0);
    let top_curve_data = extract_iso_u(v_deg, &v_knots_vec, &mm_rows, weights_ref, v1);
    let left_curve_data = extract_iso_v(u_deg, &u_knots_vec, &mm_rows, weights_ref, u0);
    let right_curve_data = extract_iso_v(u_deg, &u_knots_vec, &mm_rows, weights_ref, u1);
    let (Some(bot_c), Some(top_c), Some(left_c), Some(right_c)) = (
        bot_curve_data,
        top_curve_data,
        left_curve_data,
        right_curve_data,
    ) else {
        out.failures = 1;
        return Ok(out);
    };

    let p00 = eval_curve_1d(u_deg, &u_knots_vec, &bot_c.0, bot_c.1.as_deref(), u0);
    let p10 = eval_curve_1d(u_deg, &u_knots_vec, &bot_c.0, bot_c.1.as_deref(), u1);
    let p11 = eval_curve_1d(u_deg, &u_knots_vec, &top_c.0, top_c.1.as_deref(), u1);
    let p01 = eval_curve_1d(u_deg, &u_knots_vec, &top_c.0, top_c.1.as_deref(), u0);
    let (Some(p00), Some(p10), Some(p11), Some(p01)) = (p00, p10, p11, p01) else {
        out.failures = 1;
        return Ok(out);
    };

    let mut b = BrepScratch::new();
    let surf_id = b.add_surface(env, SolvedSurfaceGeometry::Nurbs(nurbs_surf))?;
    let face_id = BrepScratch::alloc_face_id(env)?;
    let loop_id = BrepScratch::alloc_loop_id(env)?;

    let v00 = alloc_vertex(env, p00)?;
    let v10 = if vec_norm(sub(p10, p00)) <= DEGENERATE_LEN_TOL {
        v00.clone()
    } else {
        alloc_vertex(env, p10)?
    };
    let v11 = if vec_norm(sub(p11, p10)) <= DEGENERATE_LEN_TOL {
        v10.clone()
    } else if vec_norm(sub(p11, p00)) <= DEGENERATE_LEN_TOL {
        v00.clone()
    } else {
        alloc_vertex(env, p11)?
    };
    let v01 = if vec_norm(sub(p01, p00)) <= DEGENERATE_LEN_TOL {
        v00.clone()
    } else if vec_norm(sub(p01, p11)) <= DEGENERATE_LEN_TOL {
        v11.clone()
    } else if vec_norm(sub(p01, p10)) <= DEGENERATE_LEN_TOL {
        v10.clone()
    } else {
        alloc_vertex(env, p01)?
    };

    let du = u1 - u0;
    let dv = v1 - v0;
    let mut coedge_ids = Vec::with_capacity(4);

    // Bottom: v = v0, u: u0 -> u1
    if !is_collapsed_poles(&bot_c.0, p00) {
        if let Some(eid) = emit_nurbs_iso_edge(
            env,
            &IsoEdgeSpec {
                degree: u_deg_u32,
                knots: &u_knots_vec,
                poles: &bot_c.0,
                weights: bot_c.1.as_deref(),
                interval: [u0, u1],
                v0: v00.clone(),
                v1: v10.clone(),
            },
        )? {
            if let Some(pc) = BrepScratch::add_pcurve_line(env, [u0, v0], [1.0, 0.0], [0.0, du])? {
                let (_, ce_id) = b.add_coedge(env, loop_id.clone(), eid, Sense::Forward, pc)?;
                coedge_ids.push(ce_id);
            }
        }
    }
    // Right: u = u1, v: v0 -> v1
    if !is_collapsed_poles(&right_c.0, p10) {
        if let Some(eid) = emit_nurbs_iso_edge(
            env,
            &IsoEdgeSpec {
                degree: v_deg_u32,
                knots: &v_knots_vec,
                poles: &right_c.0,
                weights: right_c.1.as_deref(),
                interval: [v0, v1],
                v0: v10.clone(),
                v1: v11.clone(),
            },
        )? {
            if let Some(pc) = BrepScratch::add_pcurve_line(env, [u1, v0], [0.0, 1.0], [0.0, dv])? {
                let (_, ce_id) = b.add_coedge(env, loop_id.clone(), eid, Sense::Forward, pc)?;
                coedge_ids.push(ce_id);
            }
        }
    }
    // Top: v = v1, u: u1 -> u0 (edge oriented u0 -> u1, coedge Reversed)
    if !is_collapsed_poles(&top_c.0, p01) {
        if let Some(eid) = emit_nurbs_iso_edge(
            env,
            &IsoEdgeSpec {
                degree: u_deg_u32,
                knots: &u_knots_vec,
                poles: &top_c.0,
                weights: top_c.1.as_deref(),
                interval: [u0, u1],
                v0: v01.clone(),
                v1: v11,
            },
        )? {
            if let Some(pc) = BrepScratch::add_pcurve_line(env, [u1, v1], [-1.0, 0.0], [0.0, du])? {
                let (_, ce_id) = b.add_coedge(env, loop_id.clone(), eid, Sense::Reversed, pc)?;
                coedge_ids.push(ce_id);
            }
        }
    }
    // Left: u = u0, v: v1 -> v0 (edge oriented v0 -> v1, coedge Reversed)
    if !is_collapsed_poles(&left_c.0, p00) {
        if let Some(eid) = emit_nurbs_iso_edge(
            env,
            &IsoEdgeSpec {
                degree: v_deg_u32,
                knots: &v_knots_vec,
                poles: &left_c.0,
                weights: left_c.1.as_deref(),
                interval: [v0, v1],
                v0: v00,
                v1: v01,
            },
        )? {
            if let Some(pc) = BrepScratch::add_pcurve_line(env, [u0, v1], [0.0, -1.0], [0.0, dv])? {
                let (_, ce_id) = b.add_coedge(env, loop_id.clone(), eid, Sense::Reversed, pc)?;
                coedge_ids.push(ce_id);
            }
        }
    }

    if coedge_ids.is_empty() {
        out.failures = 1;
        return Ok(out);
    }
    let Ok(ring) = LoopRing::new(coedge_ids, Vec::new()) else {
        out.failures = 1;
        return Ok(out);
    };
    let color = Color::from_rgba8(env.rgb[0], env.rgb[1], env.rgb[2], 255);
    b.push_face(face_id, surf_id, loop_id, ring)?;
    let body_id = b.finish_multi(env, "BSPLINE_SURFACE", BodyKind::Sheet, color)?;
    out.body_ids.push(body_id);
    out.bodies = 1;
    Ok(out)
}

pub(crate) struct ConeBrepSpec<'a> {
    pub(crate) origin: [f64; 3],
    pub(crate) axis: [f64; 3],
    pub(crate) ref_dir: [f64; 3],
    pub(crate) height: f64,
    pub(crate) r0: f64,
    pub(crate) r1: f64,
    pub(crate) closed: bool,
    pub(crate) label: &'a str,
    pub(crate) kind: BodyKind,
}

pub(crate) fn emit_cone_or_cylinder_brep(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    spec: &ConeBrepSpec<'_>,
) -> Result<Option<BodyId>, CodecError> {
    let is_cyl = (spec.r1 - spec.r0).abs() <= CIRCLE_RATIO_TOL * spec.r1.max(spec.r0);
    if !is_cyl && spec.r0 <= DEGENERATE_LEN_TOL {
        return emit_pointed_cone_brep(env, spec);
    }
    let side_geom = if is_cyl {
        let r = 0.5 * (spec.r0 + spec.r1);
        let Ok(cyl) =
            CylinderSurface::try_new(pt3(spec.origin), vec3(spec.axis), vec3(spec.ref_dir), r)
        else {
            return Ok(None);
        };
        SolvedSurfaceGeometry::Cylinder(cyl)
    } else {
        let half_angle = (spec.r1 - spec.r0).atan2(spec.height);
        if half_angle <= 0.0 || half_angle >= FRAC_PI_2 {
            return Ok(None);
        }
        let Ok(cone) = ConeSurface::try_new(
            pt3(spec.origin),
            vec3(spec.axis),
            vec3(spec.ref_dir),
            spec.r0,
            1.0,
            half_angle,
        ) else {
            return Ok(None);
        };
        SolvedSurfaceGeometry::Cone(cone)
    };

    let top_center = add(spec.origin, scale_vec(spec.axis, spec.height));
    let neg_axis = scale_vec(spec.axis, -1.0);
    let neg_ref = scale_vec(spec.ref_dir, -1.0);
    let mut b = BrepScratch::new();
    let side_surf = b.add_surface(env, side_geom)?;

    let vb0 = alloc_vertex(env, add(spec.origin, scale_vec(spec.ref_dir, spec.r0)))?;
    let vb1 = alloc_vertex(env, sub(spec.origin, scale_vec(spec.ref_dir, spec.r0)))?;
    let vt0 = alloc_vertex(env, add(top_center, scale_vec(spec.ref_dir, spec.r1)))?;
    let vt1 = alloc_vertex(env, sub(top_center, scale_vec(spec.ref_dir, spec.r1)))?;

    let Ok(cb0) = CircleCurve::try_new(
        pt3(spec.origin),
        vec3(spec.axis),
        vec3(spec.ref_dir),
        spec.r0,
    ) else {
        return Ok(None);
    };
    let Ok(cb1) = CircleCurve::try_new(pt3(spec.origin), vec3(spec.axis), vec3(neg_ref), spec.r0)
    else {
        return Ok(None);
    };
    let Ok(ct0) = CircleCurve::try_new(
        pt3(top_center),
        vec3(spec.axis),
        vec3(spec.ref_dir),
        spec.r1,
    ) else {
        return Ok(None);
    };
    let Ok(ct1) = CircleCurve::try_new(pt3(top_center), vec3(spec.axis), vec3(neg_ref), spec.r1)
    else {
        return Ok(None);
    };
    let eb0 = push_bounded_edge(
        env,
        SolvedCurveGeometry::Circle(cb0),
        [0.0, PI],
        vb0.clone(),
        vb1.clone(),
    )?;
    let eb1 = push_bounded_edge(
        env,
        SolvedCurveGeometry::Circle(cb1),
        [0.0, PI],
        vb1.clone(),
        vb0.clone(),
    )?;
    let et0 = push_bounded_edge(
        env,
        SolvedCurveGeometry::Circle(ct0),
        [0.0, PI],
        vt0.clone(),
        vt1.clone(),
    )?;
    let et1 = push_bounded_edge(
        env,
        SolvedCurveGeometry::Circle(ct1),
        [0.0, PI],
        vt1.clone(),
        vt0.clone(),
    )?;

    let p_b0 = add(spec.origin, scale_vec(spec.ref_dir, spec.r0));
    let p_t0 = add(top_center, scale_vec(spec.ref_dir, spec.r1));
    let p_b1 = sub(spec.origin, scale_vec(spec.ref_dir, spec.r0));
    let p_t1 = sub(top_center, scale_vec(spec.ref_dir, spec.r1));
    let d0 = sub(p_t0, p_b0);
    let d1 = sub(p_t1, p_b1);
    let slant_len = vec_norm(d0);
    if slant_len <= DEGENERATE_LEN_TOL {
        return Ok(None);
    }
    let Ok(l0) = LineCurve::try_new(pt3(p_b0), vec3(scale_vec(d0, 1.0 / slant_len))) else {
        return Ok(None);
    };
    let Ok(l1) = LineCurve::try_new(pt3(p_b1), vec3(scale_vec(d1, 1.0 / slant_len))) else {
        return Ok(None);
    };
    let el0 = push_bounded_edge(
        env,
        SolvedCurveGeometry::Line(l0),
        [0.0, slant_len],
        vb0,
        vt0,
    )?;
    let el1 = push_bounded_edge(
        env,
        SolvedCurveGeometry::Line(l1),
        [0.0, slant_len],
        vb1,
        vt1,
    )?;

    // Side face 0: u in [0, PI], v in [0, height].
    let f_s0 = BrepScratch::alloc_face_id(env)?;
    let l_s0 = BrepScratch::alloc_loop_id(env)?;
    let (Some(pc0b), Some(pc0r), Some(pc0t), Some(pc0l)) = (
        BrepScratch::add_pcurve_line(env, [0.0, 0.0], [1.0, 0.0], [0.0, PI])?,
        BrepScratch::add_pcurve_line(env, [PI, 0.0], [0.0, 1.0], [0.0, spec.height])?,
        BrepScratch::add_pcurve_line(env, [PI, spec.height], [-1.0, 0.0], [0.0, PI])?,
        BrepScratch::add_pcurve_line(env, [0.0, spec.height], [0.0, -1.0], [0.0, spec.height])?,
    ) else {
        return Ok(None);
    };
    let (s0b, s0b_id) = b.add_coedge(env, l_s0.clone(), eb0.clone(), Sense::Forward, pc0b)?;
    let (s0r, s0r_id) = b.add_coedge(env, l_s0.clone(), el1.clone(), Sense::Forward, pc0r)?;
    let (s0t, s0t_id) = b.add_coedge(env, l_s0.clone(), et0.clone(), Sense::Reversed, pc0t)?;
    let (s0l, s0l_id) = b.add_coedge(env, l_s0.clone(), el0.clone(), Sense::Reversed, pc0l)?;
    let Ok(r_s0) = LoopRing::new(vec![s0b_id, s0r_id, s0t_id, s0l_id], Vec::new()) else {
        return Ok(None);
    };
    b.push_face(f_s0, side_surf.clone(), l_s0, r_s0)?;

    // Side face 1: u in [PI, TAU], v in [0, height].
    let f_s1 = BrepScratch::alloc_face_id(env)?;
    let l_s1 = BrepScratch::alloc_loop_id(env)?;
    let (Some(pc1b), Some(pc1r), Some(pc1t), Some(pc1l)) = (
        BrepScratch::add_pcurve_line(env, [PI, 0.0], [1.0, 0.0], [0.0, PI])?,
        BrepScratch::add_pcurve_line(env, [TAU, 0.0], [0.0, 1.0], [0.0, spec.height])?,
        BrepScratch::add_pcurve_line(env, [TAU, spec.height], [-1.0, 0.0], [0.0, PI])?,
        BrepScratch::add_pcurve_line(env, [PI, spec.height], [0.0, -1.0], [0.0, spec.height])?,
    ) else {
        return Ok(None);
    };
    let (s1b, s1b_id) = b.add_coedge(env, l_s1.clone(), eb1.clone(), Sense::Forward, pc1b)?;
    let (s1r, s1r_id) = b.add_coedge(env, l_s1.clone(), el0, Sense::Forward, pc1r)?;
    let (s1t, s1t_id) = b.add_coedge(env, l_s1.clone(), et1.clone(), Sense::Reversed, pc1t)?;
    let (s1l, s1l_id) = b.add_coedge(env, l_s1.clone(), el1, Sense::Reversed, pc1l)?;
    let Ok(r_s1) = LoopRing::new(vec![s1b_id, s1r_id, s1t_id, s1l_id], Vec::new()) else {
        return Ok(None);
    };
    b.push_face(f_s1, side_surf, l_s1, r_s1)?;

    b.pair_coedges(s0l, s1r);
    b.pair_coedges(s0r, s1l);

    if spec.closed {
        let Ok(bot_plane) =
            PlaneSurface::try_new(pt3(spec.origin), vec3(neg_axis), vec3(spec.ref_dir))
        else {
            return Ok(None);
        };
        let Ok(top_plane) =
            PlaneSurface::try_new(pt3(top_center), vec3(spec.axis), vec3(spec.ref_dir))
        else {
            return Ok(None);
        };
        let bot_surf = b.add_surface(env, SolvedSurfaceGeometry::Plane(bot_plane))?;
        let top_surf = b.add_surface(env, SolvedSurfaceGeometry::Plane(top_plane))?;

        let f_bot = BrepScratch::alloc_face_id(env)?;
        let l_bot = BrepScratch::alloc_loop_id(env)?;
        let (Some(pcb0), Some(pcb1)) = (
            BrepScratch::add_pcurve_circle(env, [-1.0, 0.0], [0.0, -1.0], spec.r0)?,
            BrepScratch::add_pcurve_circle(env, [1.0, 0.0], [0.0, 1.0], spec.r0)?,
        ) else {
            return Ok(None);
        };
        let (bb0, bb0_id) = b.add_coedge(env, l_bot.clone(), eb0, Sense::Reversed, pcb0)?;
        let (bb1, bb1_id) = b.add_coedge(env, l_bot.clone(), eb1, Sense::Reversed, pcb1)?;
        let Ok(r_bot) = LoopRing::new(vec![bb1_id, bb0_id], Vec::new()) else {
            return Ok(None);
        };
        b.push_face(f_bot, bot_surf, l_bot, r_bot)?;

        let f_top = BrepScratch::alloc_face_id(env)?;
        let l_top = BrepScratch::alloc_loop_id(env)?;
        let (Some(pct0), Some(pct1)) = (
            BrepScratch::add_pcurve_circle(env, [1.0, 0.0], [0.0, 1.0], spec.r1)?,
            BrepScratch::add_pcurve_circle(env, [-1.0, 0.0], [0.0, -1.0], spec.r1)?,
        ) else {
            return Ok(None);
        };
        let (tt0, tt0_id) = b.add_coedge(env, l_top.clone(), et0, Sense::Forward, pct0)?;
        let (tt1, tt1_id) = b.add_coedge(env, l_top.clone(), et1, Sense::Forward, pct1)?;
        let Ok(r_top) = LoopRing::new(vec![tt0_id, tt1_id], Vec::new()) else {
            return Ok(None);
        };
        b.push_face(f_top, top_surf, l_top, r_top)?;

        b.pair_coedges(s0b, bb0);
        b.pair_coedges(s1b, bb1);
        b.pair_coedges(s0t, tt0);
        b.pair_coedges(s1t, tt1);
    }

    let color = Color::from_rgba8(env.rgb[0], env.rgb[1], env.rgb[2], 255);
    b.finish_multi(env, spec.label, spec.kind, color).map(Some)
}

fn emit_pointed_cone_brep(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    spec: &ConeBrepSpec<'_>,
) -> Result<Option<BodyId>, CodecError> {
    let half_angle = spec.r1.atan2(spec.height);
    if half_angle <= 0.0 || half_angle >= FRAC_PI_2 {
        return Ok(None);
    }
    let Ok(cone) = ConeSurface::try_new(
        pt3(spec.origin),
        vec3(spec.axis),
        vec3(spec.ref_dir),
        0.0,
        1.0,
        half_angle,
    ) else {
        return Ok(None);
    };
    let cap_center = add(spec.origin, scale_vec(spec.axis, spec.height));
    let neg_ref = scale_vec(spec.ref_dir, -1.0);
    let p0 = add(cap_center, scale_vec(spec.ref_dir, spec.r1));
    let p1 = sub(cap_center, scale_vec(spec.ref_dir, spec.r1));

    let mut b = BrepScratch::new();
    let cone_surf = b.add_surface(env, SolvedSurfaceGeometry::Cone(cone))?;
    let v_apex = alloc_vertex(env, spec.origin)?;
    let vt0 = alloc_vertex(env, p0)?;
    let vt1 = alloc_vertex(env, p1)?;

    let Ok(ct0) = CircleCurve::try_new(
        pt3(cap_center),
        vec3(spec.axis),
        vec3(spec.ref_dir),
        spec.r1,
    ) else {
        return Ok(None);
    };
    let Ok(ct1) = CircleCurve::try_new(pt3(cap_center), vec3(spec.axis), vec3(neg_ref), spec.r1)
    else {
        return Ok(None);
    };
    let et0 = push_bounded_edge(
        env,
        SolvedCurveGeometry::Circle(ct0),
        [0.0, PI],
        vt0.clone(),
        vt1.clone(),
    )?;
    let et1 = push_bounded_edge(
        env,
        SolvedCurveGeometry::Circle(ct1),
        [0.0, PI],
        vt1.clone(),
        vt0.clone(),
    )?;

    let d0 = sub(p0, spec.origin);
    let d1 = sub(p1, spec.origin);
    let slant_len = vec_norm(d0);
    if slant_len <= DEGENERATE_LEN_TOL {
        return Ok(None);
    }
    let Ok(l0) = LineCurve::try_new(pt3(spec.origin), vec3(scale_vec(d0, 1.0 / slant_len))) else {
        return Ok(None);
    };
    let Ok(l1) = LineCurve::try_new(pt3(spec.origin), vec3(scale_vec(d1, 1.0 / slant_len))) else {
        return Ok(None);
    };
    let el0 = push_bounded_edge(
        env,
        SolvedCurveGeometry::Line(l0),
        [0.0, slant_len],
        v_apex.clone(),
        vt0,
    )?;
    let el1 = push_bounded_edge(
        env,
        SolvedCurveGeometry::Line(l1),
        [0.0, slant_len],
        v_apex,
        vt1,
    )?;

    let f_s0 = BrepScratch::alloc_face_id(env)?;
    let l_s0 = BrepScratch::alloc_loop_id(env)?;
    let (Some(pc0r), Some(pc0t), Some(pc0l)) = (
        BrepScratch::add_pcurve_line(env, [PI, 0.0], [0.0, 1.0], [0.0, spec.height])?,
        BrepScratch::add_pcurve_line(env, [PI, spec.height], [-1.0, 0.0], [0.0, PI])?,
        BrepScratch::add_pcurve_line(env, [0.0, spec.height], [0.0, -1.0], [0.0, spec.height])?,
    ) else {
        return Ok(None);
    };
    let (s0r, s0r_id) = b.add_coedge(env, l_s0.clone(), el1.clone(), Sense::Forward, pc0r)?;
    let (s0t, s0t_id) = b.add_coedge(env, l_s0.clone(), et0.clone(), Sense::Reversed, pc0t)?;
    let (s0l, s0l_id) = b.add_coedge(env, l_s0.clone(), el0.clone(), Sense::Reversed, pc0l)?;
    let Ok(r_s0) = LoopRing::new(vec![s0r_id, s0t_id, s0l_id], Vec::new()) else {
        return Ok(None);
    };
    b.push_face(f_s0, cone_surf.clone(), l_s0, r_s0)?;

    let f_s1 = BrepScratch::alloc_face_id(env)?;
    let l_s1 = BrepScratch::alloc_loop_id(env)?;
    let (Some(pc1r), Some(pc1t), Some(pc1l)) = (
        BrepScratch::add_pcurve_line(env, [TAU, 0.0], [0.0, 1.0], [0.0, spec.height])?,
        BrepScratch::add_pcurve_line(env, [TAU, spec.height], [-1.0, 0.0], [0.0, PI])?,
        BrepScratch::add_pcurve_line(env, [PI, spec.height], [0.0, -1.0], [0.0, spec.height])?,
    ) else {
        return Ok(None);
    };
    let (s1r, s1r_id) = b.add_coedge(env, l_s1.clone(), el0, Sense::Forward, pc1r)?;
    let (s1t, s1t_id) = b.add_coedge(env, l_s1.clone(), et1.clone(), Sense::Reversed, pc1t)?;
    let (s1l, s1l_id) = b.add_coedge(env, l_s1.clone(), el1, Sense::Reversed, pc1l)?;
    let Ok(r_s1) = LoopRing::new(vec![s1r_id, s1t_id, s1l_id], Vec::new()) else {
        return Ok(None);
    };
    b.push_face(f_s1, cone_surf, l_s1, r_s1)?;

    b.pair_coedges(s0l, s1r);
    b.pair_coedges(s0r, s1l);

    if spec.closed {
        let Ok(cap_plane) =
            PlaneSurface::try_new(pt3(cap_center), vec3(spec.axis), vec3(spec.ref_dir))
        else {
            return Ok(None);
        };
        let cap_surf = b.add_surface(env, SolvedSurfaceGeometry::Plane(cap_plane))?;
        let f_cap = BrepScratch::alloc_face_id(env)?;
        let l_cap = BrepScratch::alloc_loop_id(env)?;
        let (Some(pct0), Some(pct1)) = (
            BrepScratch::add_pcurve_circle(env, [1.0, 0.0], [0.0, 1.0], spec.r1)?,
            BrepScratch::add_pcurve_circle(env, [-1.0, 0.0], [0.0, -1.0], spec.r1)?,
        ) else {
            return Ok(None);
        };
        let (tt0, tt0_id) = b.add_coedge(env, l_cap.clone(), et0, Sense::Forward, pct0)?;
        let (tt1, tt1_id) = b.add_coedge(env, l_cap.clone(), et1, Sense::Forward, pct1)?;
        let Ok(r_cap) = LoopRing::new(vec![tt0_id, tt1_id], Vec::new()) else {
            return Ok(None);
        };
        b.push_face(f_cap, cap_surf, l_cap, r_cap)?;
        b.pair_coedges(s0t, tt0);
        b.pair_coedges(s1t, tt1);
    }

    let color = Color::from_rgba8(env.rgb[0], env.rgb[1], env.rgb[2], 255);
    b.finish_multi(env, spec.label, spec.kind, color).map(Some)
}

pub(crate) struct BrepScratch {
    surfaces: Vec<SurfaceId>,
    faces: Vec<Face>,
    loops: Vec<Loop>,
    coedges: Vec<Coedge>,
}

impl BrepScratch {
    pub(crate) fn new() -> Self {
        Self {
            surfaces: Vec::new(),
            faces: Vec::new(),
            loops: Vec::new(),
            coedges: Vec::new(),
        }
    }

    pub(crate) fn add_surface(
        &mut self,
        env: &mut SurfaceLowerEnv<'_, '_, '_>,
        geom: SolvedSurfaceGeometry,
    ) -> Result<SurfaceId, CodecError> {
        let seq = (env.alloc_seq)()?;
        let sid = SurfaceId::mint(format!("dgn:geometry:surface#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid surface id: {e}")))?;
        env.ctx.charge_entities(1, "DGN V7 surface")?;
        env.ir
            .geometry
            .surfaces
            .push(Surface::new(sid.clone(), SurfaceGeometry::Solved(geom)));
        self.surfaces.push(sid.clone());
        Ok(sid)
    }

    pub(crate) fn alloc_face_id(
        env: &mut SurfaceLowerEnv<'_, '_, '_>,
    ) -> Result<FaceId, CodecError> {
        let seq = (env.alloc_seq)()?;
        FaceId::mint(format!("dgn:geometry:face#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid face id: {e}")))
    }

    pub(crate) fn alloc_loop_id(
        env: &mut SurfaceLowerEnv<'_, '_, '_>,
    ) -> Result<LoopId, CodecError> {
        let seq = (env.alloc_seq)()?;
        LoopId::mint(format!("dgn:geometry:loop#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid loop id: {e}")))
    }

    fn add_pcurve_line(
        env: &mut SurfaceLowerEnv<'_, '_, '_>,
        origin: [f64; 2],
        dir: [f64; 2],
        interval: [f64; 2],
    ) -> Result<Option<PcurveUse>, CodecError> {
        let Ok(line) = LinePcurve::try_new(
            Point2::new(origin[0], origin[1]),
            Point2::new(dir[0], dir[1]),
        ) else {
            return Ok(None);
        };
        let seq = (env.alloc_seq)()?;
        let pc_id = PcurveId::mint(format!("dgn:geometry:pcurve#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid pcurve id: {e}")))?;
        env.ctx.charge_entities(1, "DGN V7 pcurve")?;
        env.ir.geometry.pcurves.push(Pcurve {
            id: pc_id.clone(),
            geometry: PcurveGeometry::Line(line),
            metadata: PcurveMetadata::default(),
        });
        Ok(PcurveUse::over(pc_id, interval, false).ok())
    }

    pub(crate) fn add_pcurve_segment(
        env: &mut SurfaceLowerEnv<'_, '_, '_>,
        p0: [f64; 2],
        p1: [f64; 2],
    ) -> Result<Option<PcurveUse>, CodecError> {
        let dx = p1[0] - p0[0];
        let dy = p1[1] - p0[1];
        let len = (dx * dx + dy * dy).sqrt();
        if len <= DEGENERATE_LEN_TOL {
            return Ok(None);
        }
        Self::add_pcurve_line(env, p0, [dx / len, dy / len], [0.0, len])
    }

    fn add_pcurve_circle(
        env: &mut SurfaceLowerEnv<'_, '_, '_>,
        x_axis: [f64; 2],
        y_axis: [f64; 2],
        radius: f64,
    ) -> Result<Option<PcurveUse>, CodecError> {
        let Ok(circ) = CirclePcurve::try_new(
            Point2::new(0.0, 0.0),
            Point2::new(x_axis[0], x_axis[1]),
            Point2::new(y_axis[0], y_axis[1]),
            radius,
        ) else {
            return Ok(None);
        };
        let seq = (env.alloc_seq)()?;
        let pc_id = PcurveId::mint(format!("dgn:geometry:pcurve#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid pcurve id: {e}")))?;
        env.ctx.charge_entities(1, "DGN V7 circle pcurve")?;
        env.ir.geometry.pcurves.push(Pcurve {
            id: pc_id.clone(),
            geometry: PcurveGeometry::Circle(circ),
            metadata: PcurveMetadata::default(),
        });
        Ok(PcurveUse::over(pc_id, [0.0, PI], false).ok())
    }

    pub(crate) fn add_coedge(
        &mut self,
        env: &mut SurfaceLowerEnv<'_, '_, '_>,
        owner_loop: LoopId,
        edge: EdgeId,
        sense: Sense,
        pcurve: PcurveUse,
    ) -> Result<(usize, CoedgeId), CodecError> {
        let seq = (env.alloc_seq)()?;
        let ce_id = CoedgeId::mint(format!("dgn:geometry:coedge#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid coedge id: {e}")))?;
        let idx = self.coedges.len();
        let mut ce = Coedge::new(ce_id.clone(), owner_loop, edge, ce_id.clone(), sense);
        ce.pcurves.push(pcurve);
        self.coedges.push(ce);
        Ok((idx, ce_id))
    }

    pub(crate) fn pair_coedges(&mut self, a: usize, b: usize) {
        if let (Some(id_a), Some(id_b)) = (
            self.coedges.get(a).map(|c| c.id.clone()),
            self.coedges.get(b).map(|c| c.id.clone()),
        ) {
            if let Some(ca) = self.coedges.get_mut(a) {
                ca.radial_next = id_b;
            }
            if let Some(cb) = self.coedges.get_mut(b) {
                cb.radial_next = id_a;
            }
        }
    }

    pub(crate) fn push_face(
        &mut self,
        face_id: FaceId,
        surface_id: SurfaceId,
        loop_id: LoopId,
        ring: LoopRing,
    ) -> Result<(), CodecError> {
        self.loops.push(Loop {
            id: loop_id.clone(),
            face: face_id.clone(),
            boundary: LoopBoundary::Ring(ring),
        });
        let placeholder_shell = ShellId::mint("dgn:geometry:shell#0")
            .map_err(|e| CodecError::Malformed(format!("invalid placeholder shell id: {e}")))?;
        self.faces.push(Face::new(
            face_id,
            placeholder_shell,
            surface_id,
            Sense::Forward,
            FaceLoops::Classified {
                outer: loop_id,
                inner: Vec::new(),
            },
        ));
        Ok(())
    }

    pub(crate) fn finish_multi(
        mut self,
        env: &mut SurfaceLowerEnv<'_, '_, '_>,
        name: &str,
        kind: BodyKind,
        color: Color,
    ) -> Result<BodyId, CodecError> {
        let seq = (env.alloc_seq)()?;
        let body_id = BodyId::mint(format!("dgn:geometry:body#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid body id: {e}")))?;
        let region_id = RegionId::mint(format!("dgn:geometry:region#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid region id: {e}")))?;
        let shell_id = ShellId::mint(format!("dgn:geometry:shell#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid shell id: {e}")))?;
        for face in &mut self.faces {
            face.shell = shell_id.clone();
            face.color = Some(color);
        }
        let total = self
            .faces
            .len()
            .checked_add(self.coedges.len())
            .and_then(|n| n.checked_add(self.loops.len()))
            .and_then(|n| n.checked_add(3))
            .ok_or_else(|| CodecError::Malformed("DGN V7 entity count overflow".to_owned()))?;
        env.ctx.charge_entities(
            cadmpeg_core::decode::u64_from_index(total),
            "DGN V7 surface/solid body",
        )?;
        env.ir.geometry.coedges.extend(self.coedges);
        env.ir.geometry.loops.extend(self.loops);
        env.ir.geometry.faces.extend(self.faces);
        env.ir
            .geometry
            .shells
            .push(Shell::new(shell_id.clone(), region_id.clone()));
        env.ir
            .geometry
            .regions
            .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
        let mut body = Body::new(body_id.clone(), kind);
        body.name = Some(name.to_owned());
        body.color = Some(color);
        env.ir.geometry.bodies.push(body);
        Ok(body_id)
    }
}

pub(crate) fn alloc_vertex(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    p: [f64; 3],
) -> Result<VertexId, CodecError> {
    let seq = (env.alloc_seq)()?;
    let pid = PointId::mint(format!("dgn:geometry:point#{seq}"))
        .map_err(|e| CodecError::Malformed(format!("invalid point id: {e}")))?;
    let vid = VertexId::mint(format!("dgn:geometry:vertex#{seq}"))
        .map_err(|e| CodecError::Malformed(format!("invalid vertex id: {e}")))?;
    let fp = FinitePoint3::new(pt3(p))
        .ok_or_else(|| CodecError::Malformed("non-finite vertex position".to_owned()))?;
    env.ctx.charge_entities(2, "DGN V7 point and vertex")?;
    env.ir
        .geometry
        .points
        .push(Point::new(pid.clone(), fp, None));
    env.ir.geometry.vertices.push(Vertex::new(vid.clone(), pid));
    Ok(vid)
}

fn push_curve_edge(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    geom: SolvedCurveGeometry,
    range: Option<ParameterInterval>,
    ends: Option<EdgeEnds>,
) -> Result<EdgeId, CodecError> {
    let seq = (env.alloc_seq)()?;
    let cid = CurveId::mint(format!("dgn:geometry:curve#{seq}"))
        .map_err(|e| CodecError::Malformed(format!("invalid curve id: {e}")))?;
    let eid = EdgeId::mint(format!("dgn:geometry:edge#{seq}"))
        .map_err(|e| CodecError::Malformed(format!("invalid edge id: {e}")))?;
    env.ctx.charge_entities(2, "DGN V7 curve and edge")?;
    env.ir
        .geometry
        .curves
        .push(Curve::new(cid.clone(), CurveGeometry::Solved(geom)));
    let carrier = match range {
        Some(r) => EdgeCarrier::Bounded(cid, r),
        None => EdgeCarrier::Curve(cid),
    };
    let mut edge = Edge::new(eid.clone(), carrier);
    edge.ends = ends;
    env.ir.geometry.edges.push(edge);
    Ok(eid)
}

fn push_bounded_edge(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    geom: SolvedCurveGeometry,
    interval: [f64; 2],
    start: VertexId,
    end: VertexId,
) -> Result<EdgeId, CodecError> {
    let range = ParameterInterval::new(interval)
        .map_err(|_| CodecError::Malformed("invalid edge parameter interval".to_owned()))?;
    push_curve_edge(env, geom, Some(range), Some(EdgeEnds::new(start, end)))
}

pub(crate) fn emit_line_edge_pts(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    p0: [f64; 3],
    p1: [f64; 3],
    v0: &VertexId,
    v1: &VertexId,
) -> Result<Option<EdgeId>, CodecError> {
    let d = sub(p1, p0);
    let len = vec_norm(d);
    if len <= DEGENERATE_LEN_TOL {
        return Ok(None);
    }
    let Ok(line) = LineCurve::try_new(pt3(p0), vec3(scale_vec(d, 1.0 / len))) else {
        return Ok(None);
    };
    Ok(Some(push_bounded_edge(
        env,
        SolvedCurveGeometry::Line(line),
        [0.0, len],
        v0.clone(),
        v1.clone(),
    )?))
}

fn push_wire_body(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    _header: &V7GraphicHeader,
    name: &str,
    edges: Vec<EdgeId>,
) -> Result<BodyId, CodecError> {
    let seq = (env.alloc_seq)()?;
    let ids = cadmpeg_ir::brep::wire_body::WireBodyIds {
        body: BodyId::mint(format!("dgn:geometry:body#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid body id: {e}")))?,
        region: RegionId::mint(format!("dgn:geometry:region#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid region id: {e}")))?,
        shell: ShellId::mint(format!("dgn:geometry:shell#{seq}"))
            .map_err(|e| CodecError::Malformed(format!("invalid shell id: {e}")))?,
    };
    let body_id = ids.body.clone();
    let color = Color::from_rgba8(env.rgb[0], env.rgb[1], env.rgb[2], 255);
    env.ctx.charge_entities(3, "DGN V7 wire body")?;
    if let Some(body) = env.ir.geometry.push_wire_body(ids, edges, Vec::new()) {
        body.name = Some(name.to_owned());
        body.color = Some(color);
    }
    Ok(body_id)
}

struct IsoEdgeSpec<'a> {
    degree: u32,
    knots: &'a [f64],
    poles: &'a [[f64; 3]],
    weights: Option<&'a [f64]>,
    interval: [f64; 2],
    v0: VertexId,
    v1: VertexId,
}

fn emit_nurbs_iso_edge(
    env: &mut SurfaceLowerEnv<'_, '_, '_>,
    spec: &IsoEdgeSpec<'_>,
) -> Result<Option<EdgeId>, CodecError> {
    let mut fp = Vec::with_capacity(spec.poles.len());
    for &p in spec.poles {
        let Some(f) = FinitePoint3::new(pt3(p)) else {
            return Ok(None);
        };
        fp.push(f);
    }
    let nurbs_poles = if let Some(ws) = spec.weights {
        let mut weighted = Vec::with_capacity(spec.poles.len());
        for (point, &w) in fp.into_iter().zip(ws.iter()) {
            let Some(weight) = NonZeroReal::new(w).filter(|_| w > 0.0) else {
                return Ok(None);
            };
            weighted.push(WeightedPole { point, weight });
        }
        NurbsPoles::Rational { points: weighted }
    } else {
        NurbsPoles::Polynomial { points: fp }
    };
    let Ok(kv) = KnotVector::new(spec.knots.to_vec()) else {
        return Ok(None);
    };
    let Ok(curve) = NurbsCurve::new(spec.degree, kv, nurbs_poles, false) else {
        return Ok(None);
    };
    Ok(Some(push_bounded_edge(
        env,
        SolvedCurveGeometry::Nurbs(curve),
        spec.interval,
        spec.v0.clone(),
        spec.v1.clone(),
    )?))
}

// ---------------------------------------------------------------------------
// B-spline Math Helpers
// ---------------------------------------------------------------------------

pub(crate) fn build_knot_vector(
    num_poles: usize,
    order: usize,
    full_len: usize,
    raw_knots: Option<&[f64]>,
) -> Option<Vec<f64>> {
    if let Some(rk) = raw_knots {
        if rk.len() == full_len
            && is_non_decreasing(rk)
            && rk[order.checked_sub(1)?] < rk[num_poles]
        {
            return Some(rk.to_vec());
        }
        if let Some(internal_len) = num_poles.checked_sub(order) {
            if rk.len() == internal_len {
                let lo = rk.first().copied().unwrap_or(0.5).min(0.0);
                let hi = rk.last().copied().unwrap_or(0.5).max(1.0);
                let mut out = Vec::with_capacity(full_len);
                out.extend(std::iter::repeat_n(lo, order));
                out.extend_from_slice(rk);
                out.extend(std::iter::repeat_n(hi, order));
                if is_non_decreasing(&out) && out[order.checked_sub(1)?] < out[num_poles] {
                    return Some(out);
                }
            }
        }
    }
    let spans = num_poles.checked_sub(order)?.checked_add(1)?;
    let spans_f = u32::try_from(spans).ok().map(f64::from)?;
    let mut out = Vec::with_capacity(full_len);
    out.extend(std::iter::repeat_n(0.0, order));
    for i in 1..spans {
        let i_f = u32::try_from(i).ok().map(f64::from)?;
        out.push(i_f / spans_f);
    }
    out.extend(std::iter::repeat_n(1.0, order));
    (out.len() == full_len).then_some(out)
}

fn is_non_decreasing(knots: &[f64]) -> bool {
    knots
        .windows(2)
        .all(|pair| pair[0].is_finite() && pair[1].is_finite() && pair[0] <= pair[1])
}

fn eval_homog_1d(
    degree: usize,
    knots: &[f64],
    poles: &[[f64; 3]],
    weights: Option<&[f64]>,
    param: f64,
) -> Option<[f64; 4]> {
    let n = poles.len();
    if n == 0 || degree >= n || knots.len() < n.checked_add(degree)?.checked_add(1)? {
        return None;
    }
    let last_span = n.checked_sub(1)?;
    let span = if param >= knots[n] {
        last_span
    } else if param <= knots[degree] {
        degree
    } else {
        let mut idx = degree;
        while idx < last_span && param >= knots[idx.checked_add(1)?] {
            idx = idx.checked_add(1)?;
        }
        idx
    };
    let order = degree.checked_add(1)?;
    let mut work = Vec::with_capacity(order);
    for c in 0..order {
        let pi = span.checked_sub(degree)?.checked_add(c)?;
        let p = poles[pi];
        let w = weights.and_then(|ws| ws.get(pi).copied()).unwrap_or(1.0);
        work.push([p[0] * w, p[1] * w, p[2] * w, w]);
    }
    for level in 1..=degree {
        for c in (level..=degree).rev() {
            let il = span.checked_add(c)?.checked_sub(degree)?;
            let ir = span.checked_add(1)?.checked_add(c)?.checked_sub(level)?;
            let denom = knots[ir] - knots[il];
            let alpha = if denom.abs() > 1e-15 {
                (param - knots[il]) / denom
            } else {
                0.0
            };
            let prev = work[c.checked_sub(1)?];
            let curr = work[c];
            work[c] = [
                (1.0 - alpha) * prev[0] + alpha * curr[0],
                (1.0 - alpha) * prev[1] + alpha * curr[1],
                (1.0 - alpha) * prev[2] + alpha * curr[2],
                (1.0 - alpha) * prev[3] + alpha * curr[3],
            ];
        }
    }
    Some(work[degree])
}

pub(crate) fn eval_curve_1d(
    degree: usize,
    knots: &[f64],
    poles: &[[f64; 3]],
    weights: Option<&[f64]>,
    param: f64,
) -> Option<[f64; 3]> {
    let [hx, hy, hz, hw] = eval_homog_1d(degree, knots, poles, weights, param)?;
    if !hw.is_finite() || hw.abs() <= 1e-15 {
        return None;
    }
    let pt = [hx / hw, hy / hw, hz / hw];
    pt.iter().all(|v| v.is_finite()).then_some(pt)
}

type IsoCurveData = (Vec<[f64; 3]>, Option<Vec<f64>>);

fn extract_iso_u(
    v_deg: usize,
    v_knots: &[f64],
    rows: &[Vec<[f64; 3]>],
    weights: Option<&[Vec<f64>]>,
    v_param: f64,
) -> Option<IsoCurveData> {
    let mut poles = Vec::with_capacity(rows.len());
    let mut out_w = weights.map(|_| Vec::with_capacity(rows.len()));
    for (u_idx, row) in rows.iter().enumerate() {
        let w_row = weights.and_then(|ws| ws.get(u_idx).map(Vec::as_slice));
        let [hx, hy, hz, hw] = eval_homog_1d(v_deg, v_knots, row, w_row, v_param)?;
        if !hw.is_finite() || hw <= 1e-15 {
            return None;
        }
        poles.push([hx / hw, hy / hw, hz / hw]);
        if let Some(ws) = &mut out_w {
            ws.push(hw);
        }
    }
    Some((poles, out_w))
}

fn extract_iso_v(
    u_deg: usize,
    u_knots: &[f64],
    rows: &[Vec<[f64; 3]>],
    weights: Option<&[Vec<f64>]>,
    u_param: f64,
) -> Option<IsoCurveData> {
    let nv = rows.first()?.len();
    let mut poles = Vec::with_capacity(nv);
    let mut out_w = weights.map(|_| Vec::with_capacity(nv));
    for v_idx in 0..nv {
        let col_pts: Vec<[f64; 3]> = rows.iter().map(|r| r[v_idx]).collect();
        let col_w: Option<Vec<f64>> = weights.map(|ws| ws.iter().map(|r| r[v_idx]).collect());
        let [hx, hy, hz, hw] = eval_homog_1d(u_deg, u_knots, &col_pts, col_w.as_deref(), u_param)?;
        if !hw.is_finite() || hw <= 1e-15 {
            return None;
        }
        poles.push([hx / hw, hy / hw, hz / hw]);
        if let Some(ws) = &mut out_w {
            ws.push(hw);
        }
    }
    Some((poles, out_w))
}

fn is_collapsed_poles(poles: &[[f64; 3]], anchor: [f64; 3]) -> bool {
    poles
        .iter()
        .all(|&p| vec_norm(sub(p, anchor)) <= DEGENERATE_LEN_TOL)
}

// ---------------------------------------------------------------------------
// Vector / Polygon Helpers
// ---------------------------------------------------------------------------

pub(crate) fn pt3(p: [f64; 3]) -> Point3 {
    Point3::new(p[0], p[1], p[2])
}

pub(crate) fn vec3(v: [f64; 3]) -> Vector3 {
    Vector3::new(v[0], v[1], v[2])
}

pub(crate) fn col(m: [[f64; 3]; 3], c: usize) -> [f64; 3] {
    [m[0][c], m[1][c], m[2][c]]
}

pub(crate) fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(crate) fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn scale_vec(v: [f64; 3], s: f64) -> [f64; 3] {
    [v[0] * s, v[1] * s, v[2] * s]
}

pub(crate) fn vec_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn vec_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn vec_norm(v: [f64; 3]) -> f64 {
    vec_dot(v, v).sqrt()
}

pub(crate) fn ortho_ref_dir(axis: [f64; 3], hint: [f64; 3]) -> [f64; 3] {
    let across = |value: [f64; 3]| {
        UnitVector3::normalized(axis.into())
            .and_then(|axis| axis.perpendicular_direction_above(value.into(), MATRIX_DET_TOL))
            .map(|across| {
                let across = across.as_raw();
                [across.x, across.y, across.z]
            })
    };
    across(hint).unwrap_or_else(|| {
        let fallback = if axis[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        across(fallback).unwrap_or(fallback)
    })
}

pub(crate) fn rotate_around_axis(
    p: [f64; 3],
    origin: [f64; 3],
    axis: [f64; 3],
    angle: f64,
) -> [f64; 3] {
    let v = sub(p, origin);
    let (s, c) = angle.sin_cos();
    let k_cross_v = vec_cross(axis, v);
    let k_dot_v = vec_dot(axis, v);
    let rotated = add(
        add(scale_vec(v, c), scale_vec(k_cross_v, s)),
        scale_vec(axis, k_dot_v * (1.0 - c)),
    );
    add(origin, rotated)
}

pub(crate) fn next_idx(idx: usize, count: usize) -> usize {
    idx.checked_add(1).filter(|&n| n < count).unwrap_or(0)
}

pub(crate) fn dedup_ring(pts: &mut Vec<[f64; 3]>) {
    pts.dedup_by(|a, b| vec_norm(sub(*a, *b)) <= DEGENERATE_LEN_TOL);
    while pts.len() >= 2 {
        if let (Some(&f), Some(&l)) = (pts.first(), pts.last()) {
            if vec_norm(sub(f, l)) <= DEGENERATE_LEN_TOL {
                pts.pop();
                continue;
            }
        }
        break;
    }
}

pub(crate) fn centroid(pts: &[[f64; 3]]) -> [f64; 3] {
    let mut sum = [0.0_f64; 3];
    for &p in pts {
        sum = add(sum, p);
    }
    let count_f = if let Ok(v) = u32::try_from(pts.len()) {
        f64::from(v)
    } else {
        return [0.0, 0.0, 0.0];
    };
    if count_f <= 0.0 {
        return [0.0, 0.0, 0.0];
    }
    scale_vec(sum, 1.0 / count_f)
}

pub(crate) fn polygon_plane(ring: &[[f64; 3]]) -> Option<([f64; 3], [f64; 3])> {
    if ring.len() < 3 {
        return None;
    }
    let mut n = [0.0_f64; 3];
    for i in 0..ring.len() {
        let a = ring[i];
        let b = ring[next_idx(i, ring.len())];
        n[0] += (a[1] - b[1]) * (a[2] + b[2]);
        n[1] += (a[2] - b[2]) * (a[0] + b[0]);
        n[2] += (a[0] - b[0]) * (a[1] + b[1]);
    }
    let n_len = vec_norm(n);
    if !n_len.is_finite() || n_len <= DEGENERATE_LEN_TOL {
        return None;
    }
    let normal = scale_vec(n, 1.0 / n_len);
    let e0 = sub(ring[1], ring[0]);
    let u_raw = sub(e0, scale_vec(normal, vec_dot(e0, normal)));
    let u_len = vec_norm(u_raw);
    if !u_len.is_finite() || u_len <= DEGENERATE_LEN_TOL {
        return None;
    }
    let u_axis = scale_vec(u_raw, 1.0 / u_len);
    for &p in ring {
        if vec_dot(sub(p, ring[0]), normal).abs() > PLANAR_TOL_MM {
            return None;
        }
    }
    Some((normal, u_axis))
}
