// SPDX-License-Identifier: Apache-2.0
//! Maps `HATCH` (`0x4E`) and `MPOLYGON` boundary paths to exact CADIR wire bodies
//! in WCS millimetres without duplicating referenced entity geometry.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::any::Any;
use std::f64::consts::TAU;

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve};
use cadmpeg_ir::ids::EdgeId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};

use crate::entities::curves::map::{
    append_bulge_segment, bump_count, named_wire_ids, push_arc_edge, push_closed_circle_edge,
    push_ellipse_edge, push_line_edge, push_nurbs_edge, push_wire, source_assoc, wrap_next_index,
    ArcEdgeSpec, BulgeSegmentSpec, MapContext,
};
use crate::entities::curves::spline::{
    interpolate_fit_spline, ocs_spline_to_wcs_mm, OcsSplineSpec,
};
use crate::ids::ObjectKey;
use crate::space;

/// Angular tolerance treating a hatch arc span as a full revolution.
const FULL_TURN_TOL_RAD: f64 = 1.0e-9;

struct BoundaryPlane<'a> {
    key: ObjectKey,
    elevation: f64,
    extrusion: [f64; 3],
    assoc: Option<&'a cadmpeg_ir::SourceObjectAssociation>,
}

use super::{
    HatchEdge, HatchEntity, HatchPathKind, HatchPolylineVertex, MPolygonEntity, MPolygonLoop,
};

pub(crate) fn try_map_hatch(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    payload: &Box<dyn Any>,
) -> Result<bool, ResourceLimit> {
    if let Some(e) = payload.downcast_ref::<HatchEntity>() {
        map_hatch(ctx, def_idx, key, e)
    } else if let Some(e) = payload.downcast_ref::<MPolygonEntity>() {
        Ok(map_mpolygon(ctx, def_idx, key, e))
    } else {
        Ok(false)
    }
}

fn map_hatch(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    e: &HatchEntity,
) -> Result<bool, ResourceLimit> {
    let assoc = source_assoc(key);
    let plane = BoundaryPlane {
        key,
        elevation: e.elevation,
        extrusion: e.extrusion,
        assoc: assoc.as_ref(),
    };
    let (mut eo, mut vo) = (0_u32, 0_u32);
    let mut emitted_any = false;
    for (pidx, path) in e.paths.iter().enumerate() {
        let mut edges = Vec::new();
        match &path.kind {
            HatchPathKind::Edges(segs) => {
                for seg in segs {
                    if let Some(eid) = map_hatch_edge(ctx, &plane, &mut eo, &mut vo, seg)? {
                        edges.push(eid);
                    }
                }
            }
            HatchPathKind::Polyline {
                closed, vertices, ..
            } => {
                collect_poly_loop_edges(
                    ctx, &plane, &mut eo, &mut vo, vertices, *closed, &mut edges,
                );
            }
        }
        if !edges.is_empty() {
            let role = if (path.flags & 1) != 0 {
                format!("hatch-path-{pidx}-outer")
            } else if (path.flags & 16) != 0 {
                format!("hatch-path-{pidx}-island")
            } else {
                format!("hatch-path-{pidx}")
            };
            let wids = named_wire_ids(key, &format!("hp{pidx}"));
            if push_wire(ctx, def_idx, wids, edges, Vec::new(), Some(&role)) {
                emitted_any = true;
            }
        }
    }
    if emitted_any {
        bump_count(&mut ctx.counts.hatch_fill_not_transferred);
    }
    Ok(emitted_any)
}

fn map_mpolygon(
    ctx: &mut MapContext<'_>,
    def_idx: usize,
    key: ObjectKey,
    e: &MPolygonEntity,
) -> bool {
    let assoc = source_assoc(key);
    let plane = BoundaryPlane {
        key,
        elevation: e.elevation,
        extrusion: e.extrusion,
        assoc: assoc.as_ref(),
    };
    let (mut eo, mut vo) = (0_u32, 0_u32);
    let mut emitted_any = false;
    let map_loop = |ctx: &mut MapContext<'_>,
                    lp: &MPolygonLoop,
                    tag: String,
                    eo: &mut u32,
                    vo: &mut u32|
     -> bool {
        let mut edges = Vec::new();
        collect_poly_loop_edges(ctx, &plane, eo, vo, &lp.vertices, lp.closed, &mut edges);
        if edges.is_empty() {
            return false;
        }
        let wids = named_wire_ids(key, &tag);
        push_wire(ctx, def_idx, wids, edges, Vec::new(), Some(&tag))
    };
    for (i, lp) in e.loops.iter().enumerate() {
        emitted_any |= map_loop(ctx, lp, format!("mp{i}"), &mut eo, &mut vo);
    }
    for (i, lp) in e.degenerate_loops.iter().enumerate() {
        emitted_any |= map_loop(ctx, lp, format!("mpd{i}"), &mut eo, &mut vo);
    }
    if emitted_any {
        bump_count(&mut ctx.counts.hatch_fill_not_transferred);
    }
    emitted_any
}

fn collect_poly_loop_edges(
    ctx: &mut MapContext<'_>,
    plane: &BoundaryPlane<'_>,
    eo: &mut u32,
    vo: &mut u32,
    vertices: &[HatchPolylineVertex],
    closed: bool,
    out: &mut Vec<EdgeId>,
) {
    let n = vertices.len();
    if n < 2 {
        return;
    }
    let Some(open_segs) = n.checked_sub(1) else {
        return;
    };
    let segs = if closed { n } else { open_segs };
    for (i, &a) in vertices.iter().take(segs).enumerate() {
        let Some(next) = wrap_next_index(i, n) else {
            return;
        };
        let b = vertices[next];
        if let Some(eid) = append_bulge_segment(
            ctx.ir,
            plane.key,
            eo,
            vo,
            BulgeSegmentSpec {
                p0_ocs: a.point,
                p1_ocs: b.point,
                elevation: plane.elevation,
                extrusion: plane.extrusion,
                bulge: a.bulge,
                mm_per_unit: ctx.mm_per_unit,
                assoc: plane.assoc,
            },
        ) {
            out.push(eid);
        }
    }
}

fn map_hatch_edge(
    ctx: &mut MapContext<'_>,
    plane: &BoundaryPlane<'_>,
    eo: &mut u32,
    vo: &mut u32,
    seg: &HatchEdge,
) -> Result<Option<EdgeId>, ResourceLimit> {
    let BoundaryPlane {
        key,
        elevation,
        extrusion,
        assoc,
    } = *plane;
    match seg {
        HatchEdge::Line { start, end } => {
            let p0 =
                space::ocs_to_wcs_mm([start[0], start[1], elevation], extrusion, ctx.mm_per_unit);
            let p1 = space::ocs_to_wcs_mm([end[0], end[1], elevation], extrusion, ctx.mm_per_unit);
            Ok(push_line_edge(ctx.ir, key, eo, vo, p0, p1, assoc))
        }
        HatchEdge::CircularArc {
            center,
            radius,
            start_angle,
            end_angle,
            ccw,
        } => {
            let r_mm = *radius * ctx.mm_per_unit;
            if !r_mm.is_finite() || r_mm <= 0.0 {
                return Ok(None);
            }
            let c = space::ocs_to_wcs_mm(
                [center[0], center[1], elevation],
                extrusion,
                ctx.mm_per_unit,
            );
            let (ax, ay, az) = space::arbitrary_axis_frame(extrusion);
            let (axis, u, v, t0, t1) = if *ccw {
                let sweep = f64::rem_euclid(*end_angle - *start_angle, TAU);
                let s0 = f64::rem_euclid(*start_angle, TAU);
                (az, ax, ay, s0, s0 + sweep)
            } else {
                let neg_az = [-az[0], -az[1], -az[2]];
                let neg_ay = [-ay[0], -ay[1], -ay[2]];
                let sweep = f64::rem_euclid(*start_angle - *end_angle, TAU);
                let s0 = f64::rem_euclid(-*start_angle, TAU);
                (neg_az, ax, neg_ay, s0, s0 + sweep)
            };
            let Ok(circle) = CircleCurve::try_new(
                Point3::new(c[0], c[1], c[2]),
                Vector3::new(axis[0], axis[1], axis[2]),
                Vector3::new(u[0], u[1], u[2]),
                r_mm,
            ) else {
                return Ok(None);
            };
            if (t1 - t0) <= 0.0 || cadmpeg_ir::scalar::is_full_turn(t1 - t0, FULL_TURN_TOL_RAD) {
                Ok(push_closed_circle_edge(ctx.ir, key, eo, circle, assoc))
            } else {
                let eval = |t: f64| -> [f64; 3] {
                    let (s, cs) = t.portable_sin_cos();
                    [
                        c[0] + r_mm * (cs * u[0] + s * v[0]),
                        c[1] + r_mm * (cs * u[1] + s * v[1]),
                        c[2] + r_mm * (cs * u[2] + s * v[2]),
                    ]
                };
                Ok(push_arc_edge(
                    ctx.ir,
                    key,
                    eo,
                    vo,
                    &ArcEdgeSpec {
                        circle,
                        start_param: t0,
                        end_param: t1,
                        start_mm: eval(t0),
                        end_mm: eval(t1),
                        assoc,
                    },
                ))
            }
        }
        HatchEdge::EllipticalArc {
            center,
            major_endpoint,
            minor_major_ratio,
            start_param,
            end_param,
            ccw,
        } => {
            let c = space::ocs_to_wcs_mm(
                [center[0], center[1], elevation],
                extrusion,
                ctx.mm_per_unit,
            );
            let m_wcs =
                space::ocs_dir_to_wcs([major_endpoint[0], major_endpoint[1], 0.0], extrusion);
            let m_mm = space::wcs_to_mm(m_wcs, ctx.mm_per_unit);
            let r0 = libm::sqrt(m_mm[0] * m_mm[0] + m_mm[1] * m_mm[1] + m_mm[2] * m_mm[2]);
            let r1 = r0 * *minor_major_ratio;
            if !r0.is_finite() || r0 <= 0.0 || !r1.is_finite() || r1 <= 0.0 {
                return Ok(None);
            }
            let (_, _, az) = space::arbitrary_axis_frame(extrusion);
            let axis = if *ccw {
                Vector3::new(az[0], az[1], az[2])
            } else {
                Vector3::new(-az[0], -az[1], -az[2])
            };
            let first_dir = Vector3::new(m_mm[0] / r0, m_mm[1] / r0, m_mm[2] / r0);
            let Ok((ellipse, shift)) = EllipseCurve::try_from_semiaxes(
                Point3::new(c[0], c[1], c[2]),
                axis,
                first_dir,
                [r0, r1],
            ) else {
                return Ok(None);
            };
            let span = f64::rem_euclid(*end_param - *start_param, TAU);
            let range = if span == 0.0 || cadmpeg_ir::scalar::is_full_turn(span, FULL_TURN_TOL_RAD)
            {
                None
            } else {
                let t0 = if *ccw {
                    *start_param + shift
                } else {
                    -*start_param + shift
                };
                let eff_span = if *ccw {
                    span
                } else {
                    f64::rem_euclid(*start_param - *end_param, TAU)
                };
                Some([t0, t0 + eff_span])
            };
            Ok(push_ellipse_edge(
                ctx.ir, key, eo, vo, ellipse, range, assoc,
            ))
        }
        HatchEdge::Spline {
            degree,
            periodic,
            knots,
            ctrl_pts,
            weights,
            fit_pts,
            start_tangent,
            end_tangent,
            ..
        } => {
            let nurbs = if !ctrl_pts.is_empty() && !knots.is_empty() {
                let Some(n) = ocs_spline_to_wcs_mm(OcsSplineSpec {
                    degree: *degree,
                    knots: knots.clone(),
                    ctrl_pts_2d: ctrl_pts,
                    weights: weights.clone(),
                    elevation,
                    extrusion,
                    periodic: *periodic,
                    mm_per_unit: ctx.mm_per_unit,
                }) else {
                    return Ok(None);
                };
                n
            } else if fit_pts.len() >= 2 {
                let pts_mm: Vec<[f64; 3]> = fit_pts
                    .iter()
                    .map(|p| {
                        space::ocs_to_wcs_mm([p[0], p[1], elevation], extrusion, ctx.mm_per_unit)
                    })
                    .collect();
                let bt = start_tangent.map_or([0.0; 3], |t| {
                    space::ocs_dir_to_wcs([t[0], t[1], 0.0], extrusion)
                });
                let et = end_tangent.map_or([0.0; 3], |t| {
                    space::ocs_dir_to_wcs([t[0], t[1], 0.0], extrusion)
                });
                let Some(n) = interpolate_fit_spline(&pts_mm, bt, et, 0) else {
                    return Ok(None);
                };
                n
            } else {
                return Ok(None);
            };
            push_nurbs_edge(ctx.ir, key, eo, vo, nurbs, assoc)
        }
    }
}
