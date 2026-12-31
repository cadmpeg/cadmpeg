// SPDX-License-Identifier: Apache-2.0
//! Exact analytic B-rep (`BodyKind::Solid`) emission for planar polygonal and
//! circular/annular `IFCEXTRUDEDAREASOLID` items (`IF-5399A`).
//!
//! Curved, filleted, oblique-circular, self-intersecting, or overlapping-void
//! profiles return `Ok(None)` so the caller falls back cleanly to tessellation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::{BodyId, CoedgeId, EdgeId, FaceId, LoopId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Coedge, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Sense};
use cadmpeg_ir::transform::Transform;

use crate::csg_brep::{apply_dir, apply_pt, build_cylinder_brep, ExactBrepBuilder, PlanarHoleLoop};
use crate::curves::{decode_profile_2d, Profile2D};
use crate::geom_math::{
    axis2_placement_2d, axis2_placement_any, cross, cross_2d, direction_3d, normalize,
    points_close_2d, scale, signed_area_2d, strip_closing_duplicate_2d, sub, Vec2, Vec3,
};
use crate::parse::{EntityGraph, EntityRecord};

// resource-cap: MAX_LINE_CURVE_DEPTH = 1
const MAX_LINE_CURVE_DEPTH: usize = 16;

const MIN_FILLET_TOL: f64 = 1e-9;
const MIN_INNER_RADIUS_MM: f64 = 1e-9;
const EXTRUSION_Z_EPS: f64 = 1e-7;
const PERP_XY_EPS: f64 = 1e-7;
const MIN_LOOP_AREA: f64 = 1e-9;
const SEG_EPS: f64 = 1e-9;
const MIN_RAY_DENOM: f64 = 1e-18;

/// Attempts to emit an exact analytic CADIR B-rep `BodyKind::Solid` for an
/// `IFCEXTRUDEDAREASOLID`. Returns `Ok(None)` when the extrusion should fall
/// back to the tessellation path.
pub(crate) fn try_emit_exact_extrude_brep(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
    name: Option<&str>,
) -> Result<Option<BodyId>, CodecError> {
    let Some(profile_id) = item.ref_arg(0) else {
        return Ok(None);
    };
    let Some(profile_rec) = graph.get(profile_id) else {
        return Ok(None);
    };
    let position = item
        .ref_arg(1)
        .and_then(|id| axis2_placement_any(graph, id, length_to_mm))
        .unwrap_or_else(Transform::identity);
    let Some(raw_dir) = item.ref_arg(2).and_then(|id| direction_3d(graph, id)) else {
        return Ok(None);
    };
    let Some(dir) = normalize(raw_dir) else {
        return Ok(None);
    };
    let Some(raw_depth) = item.number_arg(3) else {
        return Ok(None);
    };
    let depth = raw_depth * length_to_mm;
    if !depth.is_finite() || depth <= 0.0 || dir[2].abs() <= EXTRUSION_Z_EPS {
        return Ok(None);
    }

    let tag_base = format!("ext-{}", item.id);
    match profile_rec.type_name.as_str() {
        "IFCCIRCLEPROFILEDEF" | "IFCCIRCLEHOLLOWPROFILEDEF" => {
            if dir[0].abs() > PERP_XY_EPS || dir[1].abs() > PERP_XY_EPS {
                return Ok(None);
            }
            let Some(outer_r) = profile_rec.number_arg(3).map(|v| v * length_to_mm) else {
                return Ok(None);
            };
            if !outer_r.is_finite() || outer_r <= MIN_INNER_RADIUS_MM {
                return Ok(None);
            }
            let inner_r = if profile_rec.type_name == "IFCCIRCLEHOLLOWPROFILEDEF" {
                match profile_rec.number_arg(4).map(|v| v * length_to_mm) {
                    Some(wall) if wall.is_finite() && wall > 0.0 => {
                        let r_in = outer_r - wall;
                        if r_in > MIN_INNER_RADIUS_MM {
                            Some(r_in)
                        } else {
                            None
                        }
                    }
                    _ => None,
                }
            } else {
                None
            };
            let (origin_2d, x_2d, y_2d) = profile_rec
                .ref_arg(2)
                .and_then(|id| graph.get(id))
                .map_or(([0.0, 0.0], [1.0, 0.0], [0.0, 1.0]), |rec| {
                    axis2_placement_2d(graph, rec, length_to_mm)
                });
            let z_offset = if dir[2] < 0.0 { -depth } else { 0.0 };
            let Some(local_tf) = Transform::affine([
                [x_2d[0], y_2d[0], 0.0, origin_2d[0]],
                [x_2d[1], y_2d[1], 0.0, origin_2d[1]],
                [0.0, 0.0, 1.0, z_offset],
            ]) else {
                return Ok(None);
            };
            let Ok(tf) = position.compose(local_tf) else {
                return Ok(None);
            };
            emit_circular_extrude_brep(
                ctx,
                ir,
                &CircularExtrudeSpec {
                    tag_base: &tag_base,
                    name,
                    tf,
                    depth,
                    outer_r,
                    inner_r,
                },
            )
        }
        "IFCRECTANGLEPROFILEDEF"
        | "IFCRECTANGLEHOLLOWPROFILEDEF"
        | "IFCISHAPEPROFILEDEF"
        | "IFCLSHAPEPROFILEDEF"
        | "IFCTSHAPEPROFILEDEF"
        | "IFCUSHAPEPROFILEDEF"
        | "IFCCSHAPEPROFILEDEF"
        | "IFCARBITRARYCLOSEDPROFILEDEF"
        | "IFCARBITRARYPROFILEDEFWITHVOIDS" => {
            if !is_pure_planar_polygonal_profile(graph, profile_rec, length_to_mm) {
                return Ok(None);
            }
            let Ok(profile) = decode_profile_2d(graph, profile_rec, length_to_mm, angle_to_rad)
            else {
                return Ok(None);
            };
            emit_planar_extrude_brep(
                ctx,
                ir,
                PlanarExtrudeSpec {
                    tag_base: &tag_base,
                    name,
                    position,
                    dir,
                    depth,
                    profile,
                },
            )
        }
        _ => Ok(None),
    }
}

/// Checks whether a profile consists purely of straight line segments (no fillets or curves).
pub(crate) fn is_pure_planar_polygonal_profile(
    graph: &EntityGraph,
    profile: &EntityRecord,
    length_to_mm: f64,
) -> bool {
    match profile.type_name.as_str() {
        "IFCRECTANGLEPROFILEDEF"
        | "IFCISHAPEPROFILEDEF"
        | "IFCLSHAPEPROFILEDEF"
        | "IFCTSHAPEPROFILEDEF"
        | "IFCUSHAPEPROFILEDEF"
        | "IFCCSHAPEPROFILEDEF" => true,
        "IFCRECTANGLEHOLLOWPROFILEDEF" => {
            let inner_r = profile
                .number_arg(6)
                .map_or(0.0, |v| v * length_to_mm)
                .abs();
            let outer_r = profile
                .number_arg(7)
                .map_or(0.0, |v| v * length_to_mm)
                .abs();
            inner_r <= MIN_FILLET_TOL && outer_r <= MIN_FILLET_TOL
        }
        "IFCARBITRARYCLOSEDPROFILEDEF" => profile
            .ref_arg(2)
            .and_then(|id| graph.get(id))
            .is_some_and(|c| is_pure_linear_curve(graph, c, 0)),
        "IFCARBITRARYPROFILEDEFWITHVOIDS" => {
            let outer_ok = profile
                .ref_arg(2)
                .and_then(|id| graph.get(id))
                .is_some_and(|c| is_pure_linear_curve(graph, c, 0));
            if !outer_ok {
                return false;
            }
            profile.list_arg(3).is_none_or(|voids| {
                voids.iter().all(|v| {
                    v.as_ref_id()
                        .and_then(|id| graph.get(id))
                        .is_some_and(|c| is_pure_linear_curve(graph, c, 0))
                })
            })
        }
        _ => false,
    }
}

fn is_pure_linear_curve(graph: &EntityGraph, curve: &EntityRecord, depth: usize) -> bool {
    if depth >= MAX_LINE_CURVE_DEPTH {
        return false;
    }
    match curve.type_name.as_str() {
        "IFCPOLYLINE" => true,
        "IFCINDEXEDPOLYCURVE" => match curve.list_arg(1) {
            None => true,
            Some(segs) => segs.iter().all(|s| {
                let (name, _) = s.unwrap_typed();
                name == "IFCLINEINDEX"
            }),
        },
        "IFCCOMPOSITECURVE" => {
            let Some(next_depth) = depth.checked_add(1) else {
                return false;
            };
            curve.list_arg(0).is_some_and(|segs| {
                !segs.is_empty()
                    && segs.iter().all(|s| {
                        s.as_ref_id()
                            .and_then(|id| graph.get(id))
                            .filter(|rec| rec.type_name == "IFCCOMPOSITECURVESEGMENT")
                            .and_then(|rec| rec.ref_arg(2))
                            .and_then(|pid| graph.get(pid))
                            .is_some_and(|pc| is_pure_linear_curve(graph, pc, next_depth))
                    })
            })
        }
        "IFCTRIMMEDCURVE" => curve
            .ref_arg(0)
            .and_then(|id| graph.get(id))
            .is_some_and(|b| b.type_name == "IFCLINE"),
        _ => false,
    }
}

struct CircularExtrudeSpec<'a> {
    tag_base: &'a str,
    name: Option<&'a str>,
    tf: Transform,
    depth: f64,
    outer_r: f64,
    inner_r: Option<f64>,
}

fn emit_circular_extrude_brep(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    spec: &CircularExtrudeSpec<'_>,
) -> Result<Option<BodyId>, CodecError> {
    let mut b = ExactBrepBuilder::new_tagged(spec.tag_base, &ir.geometry.bodies)?;
    let res = match spec.inner_r {
        None => build_cylinder_brep(&mut b, spec.tf, spec.depth, spec.outer_r),
        Some(r_in) => build_hollow_cylinder_brep(&mut b, spec.tf, spec.depth, spec.outer_r, r_in),
    };
    if res.is_err() {
        return Ok(None);
    }
    b.finish(ctx, ir, spec.name).map(Some)
}

fn build_hollow_cylinder_brep(
    b: &mut ExactBrepBuilder,
    tf: Transform,
    h: f64,
    r_out: f64,
    r_in: f64,
) -> Result<(), String> {
    let origin = apply_pt(tf, [0.0, 0.0, 0.0]).ok_or_else(|| "non-finite origin".to_owned())?;
    let top_c = apply_pt(tf, [0.0, 0.0, h]).ok_or_else(|| "non-finite top center".to_owned())?;
    let x_dir = apply_dir(tf, [1.0, 0.0, 0.0]).ok_or_else(|| "degenerate x dir".to_owned())?;
    let z_dir = apply_dir(tf, [0.0, 0.0, 1.0]).ok_or_else(|| "degenerate z dir".to_owned())?;

    let p_ob = apply_pt(tf, [r_out, 0.0, 0.0]).ok_or_else(|| "non-finite outer bot".to_owned())?;
    let p_ot = apply_pt(tf, [r_out, 0.0, h]).ok_or_else(|| "non-finite outer top".to_owned())?;
    let p_ib = apply_pt(tf, [r_in, 0.0, 0.0]).ok_or_else(|| "non-finite inner bot".to_owned())?;
    let p_it = apply_pt(tf, [r_in, 0.0, h]).ok_or_else(|| "non-finite inner top".to_owned())?;

    let v_ob = b.add_vertex(p_ob)?;
    let v_ot = b.add_vertex(p_ot)?;
    let v_ib = b.add_vertex(p_ib)?;
    let v_it = b.add_vertex(p_it)?;

    let e_ob = b.add_circle_edge(&v_ob, origin, z_dir, x_dir, r_out)?;
    let e_ot = b.add_circle_edge(&v_ot, top_c, z_dir, x_dir, r_out)?;
    let e_os = b.add_line_edge(&v_ob, &v_ot, p_ob, p_ot)?;
    let e_ib = b.add_circle_edge(&v_ib, origin, z_dir, x_dir, r_in)?;
    let e_it = b.add_circle_edge(&v_it, top_c, z_dir, x_dir, r_in)?;
    let e_is = b.add_line_edge(&v_ib, &v_it, p_ib, p_it)?;

    let s_out = b.add_surface(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(origin[0], origin[1], origin[2]),
            Vector3::new(z_dir[0], z_dir[1], z_dir[2]),
            Vector3::new(x_dir[0], x_dir[1], x_dir[2]),
            r_out,
        )
        .map_err(str::to_owned)?,
    ))?;
    let s_in = b.add_surface(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(origin[0], origin[1], origin[2]),
            Vector3::new(z_dir[0], z_dir[1], z_dir[2]),
            Vector3::new(x_dir[0], x_dir[1], x_dir[2]),
            r_in,
        )
        .map_err(str::to_owned)?,
    ))?;
    let s_bot = b.add_surface(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(origin[0], origin[1], origin[2]),
            Vector3::new(z_dir[0], z_dir[1], z_dir[2]),
            Vector3::new(x_dir[0], x_dir[1], x_dir[2]),
        )
        .map_err(str::to_owned)?,
    ))?;
    let s_top = b.add_surface(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(top_c[0], top_c[1], top_c[2]),
            Vector3::new(z_dir[0], z_dir[1], z_dir[2]),
            Vector3::new(x_dir[0], x_dir[1], x_dir[2]),
        )
        .map_err(str::to_owned)?,
    ))?;

    // Outer cylinder wall (outward normal = +radial, Sense::Forward).
    add_cyl_side_face(
        b,
        s_out,
        Sense::Forward,
        [
            (e_ob.clone(), Sense::Forward, [0.0, 0.0], [TAU, 0.0], false),
            (e_os.clone(), Sense::Forward, [TAU, 0.0], [TAU, h], false),
            (e_ot.clone(), Sense::Reversed, [0.0, h], [TAU, h], true),
            (e_os, Sense::Reversed, [0.0, 0.0], [0.0, h], true),
        ],
    )?;

    // Inner cylinder wall (inward normal = -radial, Sense::Reversed).
    add_cyl_side_face(
        b,
        s_in,
        Sense::Reversed,
        [
            (e_is.clone(), Sense::Forward, [0.0, 0.0], [0.0, h], false),
            (e_it.clone(), Sense::Forward, [0.0, h], [TAU, h], false),
            (e_is, Sense::Reversed, [TAU, 0.0], [TAU, h], true),
            (e_ib.clone(), Sense::Reversed, [0.0, 0.0], [TAU, 0.0], true),
        ],
    )?;

    // Bottom annular cap (normal = -Z, Sense::Reversed): outer Rev, inner Fwd.
    add_annular_cap_face(
        b,
        AnnularCapSpec {
            surf_id: s_bot,
            face_sense: Sense::Reversed,
            outer_edge: e_ob,
            outer_r: r_out,
            outer_rev: true,
            inner_edge: e_ib,
            inner_r: r_in,
            inner_rev: false,
        },
    )?;

    // Top annular cap (normal = +Z, Sense::Forward): outer Fwd, inner Rev.
    add_annular_cap_face(
        b,
        AnnularCapSpec {
            surf_id: s_top,
            face_sense: Sense::Forward,
            outer_edge: e_ot,
            outer_r: r_out,
            outer_rev: false,
            inner_edge: e_it,
            inner_r: r_in,
            inner_rev: true,
        },
    )?;

    Ok(())
}

struct AnnularCapSpec {
    surf_id: cadmpeg_ir::ids::SurfaceId,
    face_sense: Sense,
    outer_edge: EdgeId,
    outer_r: f64,
    outer_rev: bool,
    inner_edge: EdgeId,
    inner_r: f64,
    inner_rev: bool,
}

fn add_cyl_side_face(
    b: &mut ExactBrepBuilder,
    surf_id: cadmpeg_ir::ids::SurfaceId,
    face_sense: Sense,
    specs: [(EdgeId, Sense, Vec2, Vec2, bool); 4],
) -> Result<(), String> {
    let fs = b.next_id()?;
    let fid = FaceId::mint(format!("ifc:model:face#{}-{fs}", b.tag)).map_err(|e| e.to_string())?;
    let lid = LoopId::mint(format!("ifc:model:loop#{}-{fs}", b.tag)).map_err(|e| e.to_string())?;
    let mut cids = Vec::with_capacity(4);
    for (eid, sense, uv0, uv1, against) in specs {
        let cs = b.next_id()?;
        let cid = CoedgeId::mint(format!("ifc:model:coedge#{}-{cs}", b.tag))
            .map_err(|e| e.to_string())?;
        let mut ce = Coedge::new(cid.clone(), lid.clone(), eid, cid.clone(), sense);
        ce.pcurves.push(b.add_pcurve_line(uv0, uv1, against)?);
        b.push_coedge(ce);
        cids.push(cid);
    }
    b.push_loop(Loop {
        id: lid.clone(),
        face: fid.clone(),
        boundary: LoopBoundary::Ring(LoopRing::new(cids, Vec::new()).map_err(|e| e.to_string())?),
    });
    b.push_face(Face::new(
        fid,
        b.shell_id.clone(),
        surf_id,
        face_sense,
        FaceLoops::classified(lid, Vec::new()),
    ));
    Ok(())
}

fn add_annular_cap_face(b: &mut ExactBrepBuilder, spec: AnnularCapSpec) -> Result<(), String> {
    let fs = b.next_id()?;
    let fid = FaceId::mint(format!("ifc:model:face#{}-{fs}", b.tag)).map_err(|e| e.to_string())?;
    let olid =
        LoopId::mint(format!("ifc:model:loop#{}-o-{fs}", b.tag)).map_err(|e| e.to_string())?;
    let ilid =
        LoopId::mint(format!("ifc:model:loop#{}-i-{fs}", b.tag)).map_err(|e| e.to_string())?;
    let ocid =
        CoedgeId::mint(format!("ifc:model:coedge#{}-o-{fs}", b.tag)).map_err(|e| e.to_string())?;
    let icid =
        CoedgeId::mint(format!("ifc:model:coedge#{}-i-{fs}", b.tag)).map_err(|e| e.to_string())?;
    let mut oce = Coedge::new(
        ocid.clone(),
        olid.clone(),
        spec.outer_edge,
        ocid.clone(),
        if spec.outer_rev {
            Sense::Reversed
        } else {
            Sense::Forward
        },
    );
    oce.pcurves
        .push(b.add_pcurve_circle_on_plane(spec.outer_r, spec.outer_rev)?);
    b.push_coedge(oce);
    let mut ice = Coedge::new(
        icid.clone(),
        ilid.clone(),
        spec.inner_edge,
        icid.clone(),
        if spec.inner_rev {
            Sense::Reversed
        } else {
            Sense::Forward
        },
    );
    ice.pcurves
        .push(b.add_pcurve_circle_on_plane(spec.inner_r, spec.inner_rev)?);
    b.push_coedge(ice);
    b.push_loop(Loop {
        id: olid.clone(),
        face: fid.clone(),
        boundary: LoopBoundary::Ring(
            LoopRing::new(vec![ocid], Vec::new()).map_err(|e| e.to_string())?,
        ),
    });
    b.push_loop(Loop {
        id: ilid.clone(),
        face: fid.clone(),
        boundary: LoopBoundary::Ring(
            LoopRing::new(vec![icid], Vec::new()).map_err(|e| e.to_string())?,
        ),
    });
    b.push_face(Face::new(
        fid,
        b.shell_id.clone(),
        spec.surf_id,
        spec.face_sense,
        FaceLoops::classified(olid, vec![ilid]),
    ));
    Ok(())
}

/// Parameters for emitting an exact planar polygonal extrusion B-rep.
pub(crate) struct PlanarExtrudeSpec<'a> {
    pub(crate) tag_base: &'a str,
    pub(crate) name: Option<&'a str>,
    pub(crate) position: Transform,
    pub(crate) dir: Vec3,
    pub(crate) depth: f64,
    pub(crate) profile: Profile2D,
}

/// Emits an exact planar polygonal prism `BodyKind::Solid` with optional inner void loops.
/// Returns `Ok(None)` if any loop is degenerate, self-intersecting, or poorly separated.
pub(crate) fn emit_planar_extrude_brep(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    spec: PlanarExtrudeSpec<'_>,
) -> Result<Option<BodyId>, CodecError> {
    let PlanarExtrudeSpec {
        tag_base,
        name,
        position,
        dir,
        depth,
        mut profile,
    } = spec;
    if !validate_and_normalize_profile(&mut profile) {
        return Ok(None);
    }
    // Always orient extrusion along +Z_local by shifting the base when dir[2] < 0.
    let (eff_pos, eff_dir) = if dir[2] >= 0.0 {
        (position, dir)
    } else {
        let shift = scale(dir, depth);
        let Some(shift_tf) = Transform::affine([
            [1.0, 0.0, 0.0, shift[0]],
            [0.0, 1.0, 0.0, shift[1]],
            [0.0, 0.0, 1.0, shift[2]],
        ]) else {
            return Ok(None);
        };
        let Ok(shifted_pos) = position.compose(shift_tf) else {
            return Ok(None);
        };
        (shifted_pos, [-dir[0], -dir[1], -dir[2]])
    };
    let offset = scale(eff_dir, depth);
    let mut b = ExactBrepBuilder::new_tagged(tag_base, &ir.geometry.bodies)?;

    let res = build_planar_prism_brep(
        &mut b,
        eff_pos,
        offset,
        eff_dir,
        1.0,
        &profile.outer,
        &profile.voids,
    );
    if res.is_err() {
        return Ok(None);
    }
    b.finish(ctx, ir, name).map(Some)
}

struct LoopTopo {
    bot_pts: Vec<Vec3>,
    top_pts: Vec<Vec3>,
    bot_edges: Vec<EdgeId>,
    top_edges: Vec<EdgeId>,
    vert_edges: Vec<EdgeId>,
}

fn add_extruded_loop(
    b: &mut ExactBrepBuilder,
    position: Transform,
    offset: Vec3,
    ring_2d: &[Vec2],
) -> Result<LoopTopo, String> {
    let n = ring_2d.len();
    let mut bot_pts = Vec::with_capacity(n);
    let mut top_pts = Vec::with_capacity(n);
    let mut bot_vs = Vec::with_capacity(n);
    let mut top_vs = Vec::with_capacity(n);
    for &[x, y] in ring_2d {
        let pb = apply_pt(position, [x, y, 0.0]).ok_or_else(|| "non-finite bot pt".to_owned())?;
        let pt = apply_pt(position, [x + offset[0], y + offset[1], offset[2]])
            .ok_or_else(|| "non-finite top pt".to_owned())?;
        bot_vs.push(b.add_vertex(pb)?);
        top_vs.push(b.add_vertex(pt)?);
        bot_pts.push(pb);
        top_pts.push(pt);
    }
    let mut bot_edges = Vec::with_capacity(n);
    let mut top_edges = Vec::with_capacity(n);
    let mut vert_edges = Vec::with_capacity(n);
    for i in 0..n {
        let next = i.checked_add(1).and_then(|v| v.checked_rem(n)).unwrap_or(0);
        bot_edges.push(b.add_line_edge(&bot_vs[i], &bot_vs[next], bot_pts[i], bot_pts[next])?);
        top_edges.push(b.add_line_edge(&top_vs[i], &top_vs[next], top_pts[i], top_pts[next])?);
        vert_edges.push(b.add_line_edge(&bot_vs[i], &top_vs[i], bot_pts[i], top_pts[i])?);
    }
    Ok(LoopTopo {
        bot_pts,
        top_pts,
        bot_edges,
        top_edges,
        vert_edges,
    })
}

fn build_planar_prism_brep(
    b: &mut ExactBrepBuilder,
    position: Transform,
    offset: Vec3,
    dir: Vec3,
    dir_sign: f64,
    outer_2d: &[Vec2],
    voids_2d: &[Vec<Vec2>],
) -> Result<(), String> {
    let outer = add_extruded_loop(b, position, offset, outer_2d)?;
    let mut voids = Vec::with_capacity(voids_2d.len());
    for v in voids_2d {
        voids.push(add_extruded_loop(b, position, offset, v)?);
    }

    let eff_dir = scale(dir, dir_sign);
    let top_n = apply_dir(position, [0.0, 0.0, dir_sign])
        .ok_or_else(|| "degenerate top normal".to_owned())?;
    let bot_n = [-top_n[0], -top_n[1], -top_n[2]];

    // Build side walls for outer (CCW) and every void (CW) loop.
    // Side normal = normalize(cross(edge_vec, eff_dir)) faces outward on outer and inward into voids.
    for lt in std::iter::once(&outer).chain(voids.iter()) {
        let n = lt.bot_pts.len();
        for i in 0..n {
            let next = i.checked_add(1).and_then(|v| v.checked_rem(n)).unwrap_or(0);
            let p0 = lt.bot_pts[i];
            let p1 = lt.bot_pts[next];
            let p2 = lt.top_pts[next];
            let p3 = lt.top_pts[i];
            let world_dir =
                apply_dir(position, eff_dir).ok_or_else(|| "degenerate side dir".to_owned())?;
            let side_n = normalize(cross(sub(p1, p0), world_dir))
                .ok_or_else(|| "degenerate side wall normal".to_owned())?;
            let side_edges = [
                (lt.bot_edges[i].clone(), true),
                (lt.vert_edges[next].clone(), true),
                (lt.top_edges[i].clone(), false),
                (lt.vert_edges[i].clone(), false),
            ];
            b.add_planar_face(&[p0, p1, p2, p3], &side_edges, side_n)?;
        }
    }

    // Top cap (+top_n): outer CCW forward, void CW forward.
    let top_outer_edges: Vec<(EdgeId, bool)> =
        outer.top_edges.iter().cloned().map(|e| (e, true)).collect();
    let mut top_hole_pts: Vec<Vec<Vec3>> = Vec::with_capacity(voids.len());
    let mut top_hole_edges: Vec<Vec<(EdgeId, bool)>> = Vec::with_capacity(voids.len());
    for v in &voids {
        top_hole_pts.push(v.top_pts.clone());
        top_hole_edges.push(v.top_edges.iter().cloned().map(|e| (e, true)).collect());
    }
    let top_holes_ref: Vec<PlanarHoleLoop<'_>> = top_hole_pts
        .iter()
        .zip(top_hole_edges.iter())
        .map(|(p, e)| (p.as_slice(), e.as_slice()))
        .collect();
    b.add_planar_face_with_holes(&outer.top_pts, &top_outer_edges, &top_holes_ref, top_n)?;

    // Bottom cap (-top_n): reverse outer and every void loop.
    let (bot_outer_pts, bot_outer_edges) = reverse_loop(&outer.bot_pts, &outer.bot_edges);
    let mut bot_hole_pts: Vec<Vec<Vec3>> = Vec::with_capacity(voids.len());
    let mut bot_hole_edges: Vec<Vec<(EdgeId, bool)>> = Vec::with_capacity(voids.len());
    for v in &voids {
        let (hp, he) = reverse_loop(&v.bot_pts, &v.bot_edges);
        bot_hole_pts.push(hp);
        bot_hole_edges.push(he);
    }
    let bot_holes_ref: Vec<PlanarHoleLoop<'_>> = bot_hole_pts
        .iter()
        .zip(bot_hole_edges.iter())
        .map(|(p, e)| (p.as_slice(), e.as_slice()))
        .collect();
    b.add_planar_face_with_holes(&bot_outer_pts, &bot_outer_edges, &bot_holes_ref, bot_n)?;

    Ok(())
}

fn reverse_loop(pts: &[Vec3], edges: &[EdgeId]) -> (Vec<Vec3>, Vec<(EdgeId, bool)>) {
    let n = pts.len();
    let mut rpts = Vec::with_capacity(n);
    let mut redges = Vec::with_capacity(n);
    // Reversed loop starting at index 0 traverses: 0 -> n-1 -> ... -> 1 -> 0,
    // using edge n-1 (rev), n-2 (rev), ..., 0 (rev).
    for step in 0..n {
        let vi = if step == 0 {
            0
        } else {
            let Some(idx) = n.checked_sub(step) else {
                return (rpts, redges);
            };
            idx
        };
        let ei = n
            .checked_sub(1)
            .and_then(|v| v.checked_sub(step))
            .unwrap_or(0);
        rpts.push(pts[vi]);
        redges.push((edges[ei].clone(), false));
    }
    (rpts, redges)
}

pub(crate) fn validate_and_normalize_profile(profile: &mut Profile2D) -> bool {
    clean_ring(&mut profile.outer);
    if profile.outer.len() < 3 {
        return false;
    }
    let outer_area = signed_area_2d(&profile.outer);
    if !outer_area.is_finite() || outer_area.abs() <= MIN_LOOP_AREA {
        return false;
    }
    if outer_area < 0.0 {
        profile.outer.reverse();
    }
    if ring_has_self_intersection(&profile.outer) {
        return false;
    }
    let mut clean_voids = Vec::with_capacity(profile.voids.len());
    for mut v in std::mem::take(&mut profile.voids) {
        clean_ring(&mut v);
        if v.len() < 3 {
            return false;
        }
        let area = signed_area_2d(&v);
        if !area.is_finite() || area.abs() <= MIN_LOOP_AREA {
            return false;
        }
        if area > 0.0 {
            v.reverse();
        }
        if ring_has_self_intersection(&v) {
            return false;
        }
        if !ring_strictly_inside(&v, &profile.outer) {
            return false;
        }
        clean_voids.push(v);
    }
    // Check voids are pairwise non-overlapping and non-intersecting.
    for i in 0..clean_voids.len() {
        let start = i.checked_add(1).unwrap_or(clean_voids.len());
        for j in start..clean_voids.len() {
            if rings_intersect(&clean_voids[i], &clean_voids[j])
                || point_in_ring_2d(clean_voids[i][0], &clean_voids[j])
                || point_in_ring_2d(clean_voids[j][0], &clean_voids[i])
            {
                return false;
            }
        }
    }
    profile.voids = clean_voids;
    true
}

fn clean_ring(pts: &mut Vec<Vec2>) {
    strip_closing_duplicate_2d(pts);
    let mut out: Vec<Vec2> = Vec::with_capacity(pts.len());
    for &p in pts.iter() {
        if out.last().is_none_or(|prev| !points_close_2d(*prev, p)) {
            out.push(p);
        }
    }
    strip_closing_duplicate_2d(&mut out);
    *pts = out;
}

fn point_in_ring_2d(p: Vec2, poly: &[Vec2]) -> bool {
    let mut inside = false;
    let n = poly.len();
    let Some(mut j) = n.checked_sub(1) else {
        return false;
    };
    for i in 0..n {
        let pi = poly[i];
        let pj = poly[j];
        if (pi[1] > p[1]) != (pj[1] > p[1]) {
            let denom = pj[1] - pi[1];
            if denom.abs() > MIN_RAY_DENOM
                && p[0] < (pj[0] - pi[0]) * (p[1] - pi[1]) / denom + pi[0]
            {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn ring_strictly_inside(inner: &[Vec2], outer: &[Vec2]) -> bool {
    if !inner.iter().all(|&p| point_in_ring_2d(p, outer)) {
        return false;
    }
    !rings_intersect(inner, outer)
}

fn ring_has_self_intersection(poly: &[Vec2]) -> bool {
    let n = poly.len();
    if n < 4 {
        return false;
    }
    for i in 0..n {
        let i_next = i.checked_add(1).and_then(|v| v.checked_rem(n)).unwrap_or(0);
        let start_j = i.checked_add(2).unwrap_or(n);
        for j in start_j..n {
            let j_next = j.checked_add(1).and_then(|v| v.checked_rem(n)).unwrap_or(0);
            if j_next == i {
                continue;
            }
            if segs_intersect_or_touch(poly[i], poly[i_next], poly[j], poly[j_next]) {
                return true;
            }
        }
    }
    false
}

fn rings_intersect(a: &[Vec2], b: &[Vec2]) -> bool {
    let na = a.len();
    let nb = b.len();
    for i in 0..na {
        let inx = i
            .checked_add(1)
            .and_then(|v| v.checked_rem(na))
            .unwrap_or(0);
        for j in 0..nb {
            let jnx = j
                .checked_add(1)
                .and_then(|v| v.checked_rem(nb))
                .unwrap_or(0);
            if segs_intersect_or_touch(a[i], a[inx], b[j], b[jnx]) {
                return true;
            }
        }
    }
    false
}

fn segs_intersect_or_touch(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> bool {
    let o1 = cross_2d(a, b, c);
    let o2 = cross_2d(a, b, d);
    let o3 = cross_2d(c, d, a);
    let o4 = cross_2d(c, d, b);
    if (o1 > SEG_EPS && o2 < -SEG_EPS || o1 < -SEG_EPS && o2 > SEG_EPS)
        && (o3 > SEG_EPS && o4 < -SEG_EPS || o3 < -SEG_EPS && o4 > SEG_EPS)
    {
        return true;
    }
    (o1.abs() <= SEG_EPS && on_seg(a, b, c))
        || (o2.abs() <= SEG_EPS && on_seg(a, b, d))
        || (o3.abs() <= SEG_EPS && on_seg(c, d, a))
        || (o4.abs() <= SEG_EPS && on_seg(c, d, b))
}

fn on_seg(a: Vec2, b: Vec2, p: Vec2) -> bool {
    p[0] >= a[0].min(b[0]) - SEG_EPS
        && p[0] <= a[0].max(b[0]) + SEG_EPS
        && p[1] >= a[1].min(b[1]) - SEG_EPS
        && p[1] <= a[1].max(b[1]) + SEG_EPS
}
