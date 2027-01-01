// SPDX-License-Identifier: Apache-2.0
//! ISO 16739-1 `IFCCSGSOLID`, `IFCCSGPRIMITIVE3D` dispatch,
//! and `IFCBOOLEANRESULT` (`DIFFERENCE`, `INTERSECTION`, `UNION`) solid evaluation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::tessellation::fan_indices;
use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::transform::Transform;

use crate::clipping::{clip_mesh_by_half_space, clip_mesh_by_polygonal_bounded_half_space};
use crate::csg_brep::{
    apply_dir, apply_pt, build_block_brep, build_cone_brep, build_cylinder_brep,
    build_pyramid_brep, build_sphere_brep, mesh_block, mesh_cone, mesh_cylinder, mesh_pyramid,
    mesh_sphere, valid_pos, ExactBrepBuilder,
};
use crate::curves::{decode_curve_2d, decode_profile_2d};
use crate::geom_math::{
    axis2_placement_any, cross, cross_2d, direction_3d, dot, normalize, signed_area_2d,
    strip_closing_duplicate_2d, sub, to_finite_point, RawMesh, Vec2, Vec3,
};
use crate::parse::{EntityGraph, EntityRecord};

// resource-cap: MAX_BOOLEAN_DEPTH = 1
const MAX_BOOLEAN_DEPTH: usize = 16;

const PLANE_EPS: f64 = 1e-6;
const NORMAL_ALIGN_EPS: f64 = 1e-6;
const NORMAL_MATCH_DOT: f64 = 1.0 - NORMAL_ALIGN_EPS;
const EXTRUSION_Z_EPS: f64 = 1e-9;
const CONVEX_TURN_EPS: f64 = 1e-9;
const QUANTIZE_SCALE: f64 = 1e4;

/// Outcome of decoding an `IFCCSGSOLID` or `IFCCSGPRIMITIVE3D`.
pub(crate) enum CsgOutcome {
    Brep(BodyId),
    Mesh(RawMesh),
    Unsupported(&'static str),
    Invalid(String),
}

/// Outcome of evaluating a boolean or solid operand.
pub(crate) enum BoolOutcome {
    Mesh(RawMesh),
    Unsupported(&'static str),
    Invalid(&'static str),
}

/// Returns `true` if `type_name` is a supported `IFCCSGPRIMITIVE3D` subtype.
pub(crate) fn is_csg_primitive(type_name: &str) -> bool {
    matches!(
        type_name,
        "IFCBLOCK"
            | "IFCRECTANGULARPYRAMID"
            | "IFCRIGHTCIRCULARCYLINDER"
            | "IFCRIGHTCIRCULARCONE"
            | "IFCSPHERE"
    )
}

/// Inputs for decoding an `IFCCSGSOLID` wrapper.
pub(crate) struct CsgDecodeInput<'a> {
    pub(crate) graph: &'a EntityGraph,
    pub(crate) item: &'a EntityRecord,
    pub(crate) length_to_mm: f64,
    pub(crate) angle_to_rad: f64,
    pub(crate) name: Option<&'a str>,
    pub(crate) eval_fallback: &'a dyn Fn(&EntityRecord, usize) -> BoolOutcome,
}

/// Decodes an `IFCCSGSOLID` wrapper into an exact analytic B-rep (for primitive
/// roots) or evaluated mesh (for boolean tree roots).
pub(crate) fn decode_csg_solid(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    input: &CsgDecodeInput<'_>,
) -> Result<CsgOutcome, CodecError> {
    let CsgDecodeInput {
        graph,
        item,
        length_to_mm,
        angle_to_rad,
        name,
        eval_fallback,
    } = *input;
    let Some(root_id) = item.ref_arg(0) else {
        return Ok(CsgOutcome::Invalid(
            "IFCCSGSOLID missing TreeRootExpression".to_owned(),
        ));
    };
    let Some(root_rec) = graph.get(root_id) else {
        return Ok(CsgOutcome::Invalid(format!(
            "TreeRootExpression #{root_id} not found"
        )));
    };
    if is_csg_primitive(&root_rec.type_name) {
        return decode_csg_primitive_brep(ctx, ir, graph, root_rec, item.id, length_to_mm, name);
    }
    match root_rec.type_name.as_str() {
        "IFCBOOLEANRESULT" | "IFCBOOLEANCLIPPINGRESULT" => {
            match decode_boolean_result(
                graph,
                root_rec,
                length_to_mm,
                angle_to_rad,
                0,
                eval_fallback,
            ) {
                BoolOutcome::Mesh(m) => Ok(CsgOutcome::Mesh(m)),
                BoolOutcome::Unsupported(r) => Ok(CsgOutcome::Unsupported(r)),
                BoolOutcome::Invalid(m) => Ok(CsgOutcome::Invalid(m.to_owned())),
            }
        }
        _ => Ok(CsgOutcome::Unsupported(
            "unsupported IFCCSGSOLID root expression",
        )),
    }
}

/// Decodes a standalone `IFCCSGPRIMITIVE3D` into an exact analytic CADIR B-rep `Body`.
pub(crate) fn decode_csg_primitive_brep(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    graph: &EntityGraph,
    prim: &EntityRecord,
    owner_id: u64,
    length_to_mm: f64,
    name: Option<&str>,
) -> Result<CsgOutcome, CodecError> {
    let tf = prim
        .ref_arg(0)
        .and_then(|id| axis2_placement_any(graph, id, length_to_mm))
        .unwrap_or_else(Transform::identity);

    let mut b = ExactBrepBuilder::new(owner_id, prim.id, &ir.geometry.bodies)?;
    let build_res = match prim.type_name.as_str() {
        "IFCBLOCK" => {
            let (Some(xl), Some(yl), Some(zl)) = (
                prim.number_arg(1).map(|v| v * length_to_mm),
                prim.number_arg(2).map(|v| v * length_to_mm),
                prim.number_arg(3).map(|v| v * length_to_mm),
            ) else {
                return Ok(CsgOutcome::Invalid(
                    "IFCBLOCK missing dimensions".to_owned(),
                ));
            };
            if !valid_pos(xl) || !valid_pos(yl) || !valid_pos(zl) {
                return Ok(CsgOutcome::Invalid(
                    "IFCBLOCK dimensions must be finite and positive".to_owned(),
                ));
            }
            build_block_brep(&mut b, tf, xl, yl, zl)
        }
        "IFCRECTANGULARPYRAMID" => {
            let (Some(xl), Some(yl), Some(h)) = (
                prim.number_arg(1).map(|v| v * length_to_mm),
                prim.number_arg(2).map(|v| v * length_to_mm),
                prim.number_arg(3).map(|v| v * length_to_mm),
            ) else {
                return Ok(CsgOutcome::Invalid(
                    "IFCRECTANGULARPYRAMID missing dimensions".to_owned(),
                ));
            };
            if !valid_pos(xl) || !valid_pos(yl) || !valid_pos(h) {
                return Ok(CsgOutcome::Invalid(
                    "IFCRECTANGULARPYRAMID dimensions must be finite and positive".to_owned(),
                ));
            }
            build_pyramid_brep(&mut b, tf, xl, yl, h)
        }
        "IFCRIGHTCIRCULARCYLINDER" => {
            let (Some(h), Some(r)) = (
                prim.number_arg(1).map(|v| v * length_to_mm),
                prim.number_arg(2).map(|v| v * length_to_mm),
            ) else {
                return Ok(CsgOutcome::Invalid(
                    "IFCRIGHTCIRCULARCYLINDER missing Height/Radius".to_owned(),
                ));
            };
            if !valid_pos(h) || !valid_pos(r) {
                return Ok(CsgOutcome::Invalid(
                    "IFCRIGHTCIRCULARCYLINDER Height/Radius must be finite and positive".to_owned(),
                ));
            }
            build_cylinder_brep(&mut b, tf, h, r)
        }
        "IFCRIGHTCIRCULARCONE" => {
            let (Some(h), Some(r)) = (
                prim.number_arg(1).map(|v| v * length_to_mm),
                prim.number_arg(2).map(|v| v * length_to_mm),
            ) else {
                return Ok(CsgOutcome::Invalid(
                    "IFCRIGHTCIRCULARCONE missing Height/BottomRadius".to_owned(),
                ));
            };
            if !valid_pos(h) || !valid_pos(r) {
                return Ok(CsgOutcome::Invalid(
                    "IFCRIGHTCIRCULARCONE Height/BottomRadius must be finite and positive"
                        .to_owned(),
                ));
            }
            build_cone_brep(&mut b, tf, h, r)
        }
        "IFCSPHERE" => {
            let Some(r) = prim.number_arg(1).map(|v| v * length_to_mm) else {
                return Ok(CsgOutcome::Invalid("IFCSPHERE missing Radius".to_owned()));
            };
            if !valid_pos(r) {
                return Ok(CsgOutcome::Invalid(
                    "IFCSPHERE Radius must be finite and positive".to_owned(),
                ));
            }
            build_sphere_brep(&mut b, tf, r)
        }
        _ => return Ok(CsgOutcome::Unsupported("unsupported IFCCSGPRIMITIVE3D")),
    };

    if let Err(msg) = build_res {
        return Ok(CsgOutcome::Invalid(msg));
    }

    b.finish(ctx, ir, name).map(CsgOutcome::Brep)
}

/// Evaluates an `IFCCSGPRIMITIVE3D` directly into a closed watertight triangle mesh
/// (for CSG boolean operations).
pub(crate) fn csg_primitive_to_mesh(
    graph: &EntityGraph,
    prim: &EntityRecord,
    length_to_mm: f64,
) -> Result<RawMesh, &'static str> {
    let tf = prim
        .ref_arg(0)
        .and_then(|id| axis2_placement_any(graph, id, length_to_mm))
        .unwrap_or_else(Transform::identity);
    match prim.type_name.as_str() {
        "IFCBLOCK" => {
            let xl = prim.number_arg(1).ok_or("IFCBLOCK missing XLength")? * length_to_mm;
            let yl = prim.number_arg(2).ok_or("IFCBLOCK missing YLength")? * length_to_mm;
            let zl = prim.number_arg(3).ok_or("IFCBLOCK missing ZLength")? * length_to_mm;
            if !valid_pos(xl) || !valid_pos(yl) || !valid_pos(zl) {
                return Err("IFCBLOCK dimensions must be finite and positive");
            }
            mesh_block(tf, xl, yl, zl)
        }
        "IFCRECTANGULARPYRAMID" => {
            let xl = prim.number_arg(1).ok_or("pyramid missing XLength")? * length_to_mm;
            let yl = prim.number_arg(2).ok_or("pyramid missing YLength")? * length_to_mm;
            let h = prim.number_arg(3).ok_or("pyramid missing Height")? * length_to_mm;
            if !valid_pos(xl) || !valid_pos(yl) || !valid_pos(h) {
                return Err("pyramid dimensions must be finite and positive");
            }
            mesh_pyramid(tf, xl, yl, h)
        }
        "IFCRIGHTCIRCULARCYLINDER" => {
            let h = prim.number_arg(1).ok_or("cylinder missing Height")? * length_to_mm;
            let r = prim.number_arg(2).ok_or("cylinder missing Radius")? * length_to_mm;
            if !valid_pos(h) || !valid_pos(r) {
                return Err("cylinder dimensions must be finite and positive");
            }
            mesh_cylinder(tf, h, r)
        }
        "IFCRIGHTCIRCULARCONE" => {
            let h = prim.number_arg(1).ok_or("cone missing Height")? * length_to_mm;
            let r = prim.number_arg(2).ok_or("cone missing BottomRadius")? * length_to_mm;
            if !valid_pos(h) || !valid_pos(r) {
                return Err("cone dimensions must be finite and positive");
            }
            mesh_cone(tf, h, r)
        }
        "IFCSPHERE" => {
            let r = prim.number_arg(1).ok_or("sphere missing Radius")? * length_to_mm;
            if !valid_pos(r) {
                return Err("sphere Radius must be finite and positive");
            }
            mesh_sphere(tf, r)
        }
        _ => Err("unsupported IFCCSGPRIMITIVE3D"),
    }
}

/// Evaluates `IFCBOOLEANRESULT` or `IFCBOOLEANCLIPPINGRESULT` (`DIFFERENCE`,
/// `INTERSECTION`, `UNION`).
pub(crate) fn decode_boolean_result(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
    depth: usize,
    eval_operand: &dyn Fn(&EntityRecord, usize) -> BoolOutcome,
) -> BoolOutcome {
    if depth >= MAX_BOOLEAN_DEPTH {
        return BoolOutcome::Invalid("boolean nesting exceeded limit");
    }
    let op = item.enum_arg(0).unwrap_or("");
    let is_clipping = item.type_name == "IFCBOOLEANCLIPPINGRESULT";
    if is_clipping && op != "DIFFERENCE" && op != "INTERSECTION" {
        return BoolOutcome::Unsupported("non-DIFFERENCE/INTERSECTION clipping operator");
    }
    if !matches!(op, "DIFFERENCE" | "INTERSECTION" | "UNION") {
        return BoolOutcome::Unsupported("unsupported boolean operator");
    }
    let Some(first_id) = item.ref_arg(1) else {
        return BoolOutcome::Invalid("missing FirstOperand");
    };
    let Some(second_id) = item.ref_arg(2) else {
        return BoolOutcome::Invalid("missing SecondOperand");
    };
    let Some(first_rec) = graph.get(first_id) else {
        return BoolOutcome::Invalid("FirstOperand not found");
    };
    let Some(second_rec) = graph.get(second_id) else {
        return BoolOutcome::Invalid("SecondOperand not found");
    };
    let Some(next_depth) = depth.checked_add(1) else {
        return BoolOutcome::Invalid("boolean nesting exceeded limit");
    };

    // Case 1: Half-space clipping operand (`IFCHALFSPACESOLID` / `IFCPOLYGONALBOUNDEDHALFSPACE`).
    if second_rec.type_name == "IFCHALFSPACESOLID"
        || second_rec.type_name == "IFCPOLYGONALBOUNDEDHALFSPACE"
    {
        if op == "UNION" {
            return BoolOutcome::Unsupported("UNION with infinite half-space is unbounded");
        }
        let base_mesh = match eval_operand(first_rec, next_depth) {
            BoolOutcome::Mesh(m) => m,
            other => return other,
        };
        return apply_half_space_op(
            graph,
            &base_mesh,
            second_rec,
            op == "INTERSECTION",
            length_to_mm,
            angle_to_rad,
        );
    }

    if is_clipping {
        return BoolOutcome::Unsupported("non-IFCHALFSPACESOLID clipping operand");
    }

    // Case 2: Solid-vs-Solid boolean (`IFCBOOLEANRESULT`).
    let mesh_a = match eval_operand(first_rec, next_depth) {
        BoolOutcome::Mesh(m) => m,
        other => return other,
    };
    let mesh_b = match eval_operand(second_rec, next_depth) {
        BoolOutcome::Mesh(m) => m,
        other => return other,
    };

    let planes_a = convex_half_spaces_for_operand(graph, first_rec, length_to_mm, angle_to_rad, 0);
    let planes_b = convex_half_spaces_for_operand(graph, second_rec, length_to_mm, angle_to_rad, 0);

    // Exact convex planar BSP boolean if both operands have outward half-space descriptions.
    if let (Some(pa), Some(pb)) = (&planes_a, &planes_b) {
        return match convex_solid_boolean(&mesh_a, pa, &mesh_b, pb, op) {
            Ok(m) => BoolOutcome::Mesh(m),
            Err(msg) => BoolOutcome::Invalid(msg),
        };
    }

    // General union of strictly disjoint solids.
    if op == "UNION" && !aabb_overlaps(&mesh_a, &mesh_b) {
        return match concatenate_meshes(&mesh_a, &mesh_b) {
            Ok(m) => BoolOutcome::Mesh(m),
            Err(msg) => BoolOutcome::Invalid(msg),
        };
    }

    // Exact single-convex intersection (when B is convex planar, keep A clipped against B).
    if op == "INTERSECTION" {
        if let Some(pb) = &planes_b {
            return match clip_mesh_by_convex_planes(&mesh_a, pb, &graph.off_outline) {
                Ok(m) => BoolOutcome::Mesh(m),
                Err(msg) => BoolOutcome::Invalid(msg),
            };
        }
        if let Some(pa) = &planes_a {
            return match clip_mesh_by_convex_planes(&mesh_b, pa, &graph.off_outline) {
                Ok(m) => BoolOutcome::Mesh(m),
                Err(msg) => BoolOutcome::Invalid(msg),
            };
        }
    }

    BoolOutcome::Unsupported("general non-convex or curved boolean combination")
}

fn apply_half_space_op(
    graph: &EntityGraph,
    base_mesh: &RawMesh,
    hs_rec: &EntityRecord,
    is_intersection: bool,
    length_to_mm: f64,
    angle_to_rad: f64,
) -> BoolOutcome {
    let is_bounded = hs_rec.type_name == "IFCPOLYGONALBOUNDEDHALFSPACE";
    let Some(surface_id) = hs_rec.ref_arg(0) else {
        return BoolOutcome::Invalid("half-space missing BaseSurface");
    };
    let Some(surface_rec) = graph.get(surface_id) else {
        return BoolOutcome::Invalid("BaseSurface not found");
    };
    if surface_rec.type_name != "IFCPLANE" {
        return BoolOutcome::Unsupported("non-planar half-space BaseSurface");
    }
    let Some(pos_tf) = surface_rec
        .ref_arg(0)
        .and_then(|id| axis2_placement_any(graph, id, length_to_mm))
    else {
        return BoolOutcome::Invalid("IFCPLANE missing valid Position");
    };
    let rows = pos_tf.rows();
    let plane_pt = [rows[0][3], rows[1][3], rows[2][3]];
    let Some(raw_n) = normalize([rows[0][2], rows[1][2], rows[2][2]]) else {
        return BoolOutcome::Invalid("degenerate IFCPLANE normal");
    };
    // AgreementFlag TRUE => normal points AWAY from half-space material.
    // DIFFERENCE keeps +normal side; INTERSECTION keeps material side (-normal).
    let agreement = hs_rec.bool_arg(1).unwrap_or(false);
    let diff_keep = if agreement {
        raw_n
    } else {
        [-raw_n[0], -raw_n[1], -raw_n[2]]
    };
    let keep_normal = if is_intersection {
        [-diff_keep[0], -diff_keep[1], -diff_keep[2]]
    } else {
        diff_keep
    };

    if is_bounded {
        let Some(prism_tf) = hs_rec
            .ref_arg(2)
            .and_then(|id| axis2_placement_any(graph, id, length_to_mm))
        else {
            return BoolOutcome::Invalid("IFCPOLYGONALBOUNDEDHALFSPACE missing Position");
        };
        let Some(boundary_id) = hs_rec.ref_arg(3) else {
            return BoolOutcome::Invalid("IFCPOLYGONALBOUNDEDHALFSPACE missing PolygonalBoundary");
        };
        let Some(boundary_rec) = graph.get(boundary_id) else {
            return BoolOutcome::Invalid("PolygonalBoundary entity not found");
        };
        let poly_2d = match decode_curve_2d(graph, boundary_rec, length_to_mm, angle_to_rad, 0) {
            Ok(p) => p,
            Err(msg) => return BoolOutcome::Invalid(msg),
        };
        let pr = prism_tf.rows();
        let prism_origin = [pr[0][3], pr[1][3], pr[2][3]];
        let (Some(prism_x), Some(prism_y)) = (
            normalize([pr[0][0], pr[1][0], pr[2][0]]),
            normalize([pr[0][1], pr[1][1], pr[2][1]]),
        ) else {
            return BoolOutcome::Invalid("degenerate IFCPOLYGONALBOUNDEDHALFSPACE Position");
        };
        if is_intersection {
            // INTERSECTION(A, bounded_HS): keep region inside material half-space AND inside polygon prism.
            let half_clipped =
                match clip_mesh_by_half_space(base_mesh, plane_pt, keep_normal, &graph.off_outline)
                {
                    Ok(m) => m,
                    Err(msg) => return BoolOutcome::Invalid(msg),
                };
            let mut poly = poly_2d;
            strip_closing_duplicate_2d(&mut poly);
            if poly.len() < 3 {
                return BoolOutcome::Invalid(
                    "PolygonalBoundary has fewer than 3 distinct vertices",
                );
            }
            if signed_area_2d(&poly) < 0.0 {
                poly.reverse();
            }
            if !is_convex_ccw_2d(&poly) {
                return BoolOutcome::Unsupported(
                    "non-convex IFCPOLYGONALBOUNDEDHALFSPACE INTERSECTION",
                );
            }
            let mut prism_planes = Vec::with_capacity(poly.len());
            let n_poly = poly.len();
            for i in 0..n_poly {
                let next = i
                    .checked_add(1)
                    .and_then(|v| v.checked_rem(n_poly))
                    .unwrap_or(0);
                let a = poly[i];
                let b = poly[next];
                let ex = b[0] - a[0];
                let ey = b[1] - a[1];
                let Some(out_n) = normalize([
                    ey * prism_x[0] - ex * prism_y[0],
                    ey * prism_x[1] - ex * prism_y[1],
                    ey * prism_x[2] - ex * prism_y[2],
                ]) else {
                    continue;
                };
                let edge_pt = [
                    prism_origin[0] + a[0] * prism_x[0] + a[1] * prism_y[0],
                    prism_origin[1] + a[0] * prism_x[1] + a[1] * prism_y[1],
                    prism_origin[2] + a[0] * prism_x[2] + a[1] * prism_y[2],
                ];
                prism_planes.push((edge_pt, out_n));
            }
            return match clip_mesh_by_convex_planes(
                &half_clipped,
                &prism_planes,
                &graph.off_outline,
            ) {
                Ok(m) => BoolOutcome::Mesh(m),
                Err(msg) => BoolOutcome::Invalid(msg),
            };
        }
        match clip_mesh_by_polygonal_bounded_half_space(
            base_mesh,
            plane_pt,
            keep_normal,
            [prism_origin, prism_x, prism_y],
            &poly_2d,
            &graph.off_outline,
        ) {
            Ok(clipped) => BoolOutcome::Mesh(clipped),
            Err(msg) => BoolOutcome::Invalid(msg),
        }
    } else {
        match clip_mesh_by_half_space(base_mesh, plane_pt, keep_normal, &graph.off_outline) {
            Ok(clipped) => BoolOutcome::Mesh(clipped),
            Err(msg) => BoolOutcome::Invalid(msg),
        }
    }
}

/// Outward-facing half-space description `(plane_pt, outward_unit_normal)` for convex planar solids.
pub(crate) fn convex_half_spaces_for_operand(
    graph: &EntityGraph,
    rec: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
    depth: usize,
) -> Option<Vec<(Vec3, Vec3)>> {
    if depth >= MAX_BOOLEAN_DEPTH {
        return None;
    }
    match rec.type_name.as_str() {
        "IFCCSGSOLID" => {
            let root = graph.get(rec.ref_arg(0)?)?;
            convex_half_spaces_for_operand(
                graph,
                root,
                length_to_mm,
                angle_to_rad,
                depth.checked_add(1)?,
            )
        }
        "IFCBLOCK" => {
            let tf = rec
                .ref_arg(0)
                .and_then(|id| axis2_placement_any(graph, id, length_to_mm))
                .unwrap_or_else(Transform::identity);
            let xl = rec.number_arg(1)? * length_to_mm;
            let yl = rec.number_arg(2)? * length_to_mm;
            let zl = rec.number_arg(3)? * length_to_mm;
            if !valid_pos(xl) || !valid_pos(yl) || !valid_pos(zl) {
                return None;
            }
            let p = |x, y, z| apply_pt(tf, [x, y, z]);
            let d = |v| apply_dir(tf, v);
            Some(vec![
                (p(0.0, 0.0, 0.0)?, d([-1.0, 0.0, 0.0])?),
                (p(xl, 0.0, 0.0)?, d([1.0, 0.0, 0.0])?),
                (p(0.0, 0.0, 0.0)?, d([0.0, -1.0, 0.0])?),
                (p(0.0, yl, 0.0)?, d([0.0, 1.0, 0.0])?),
                (p(0.0, 0.0, 0.0)?, d([0.0, 0.0, -1.0])?),
                (p(0.0, 0.0, zl)?, d([0.0, 0.0, 1.0])?),
            ])
        }
        "IFCRECTANGULARPYRAMID" => {
            let tf = rec
                .ref_arg(0)
                .and_then(|id| axis2_placement_any(graph, id, length_to_mm))
                .unwrap_or_else(Transform::identity);
            let xl = rec.number_arg(1)? * length_to_mm;
            let yl = rec.number_arg(2)? * length_to_mm;
            let h = rec.number_arg(3)? * length_to_mm;
            if !valid_pos(xl) || !valid_pos(yl) || !valid_pos(h) {
                return None;
            }
            let apex = [xl * 0.5, yl * 0.5, h];
            let corners = [
                [0.0, 0.0, 0.0],
                [xl, 0.0, 0.0],
                [xl, yl, 0.0],
                [0.0, yl, 0.0],
            ];
            let mut planes = vec![(
                apply_pt(tf, [0.0, 0.0, 0.0])?,
                apply_dir(tf, [0.0, 0.0, -1.0])?,
            )];
            for i in 0usize..4usize {
                let next = i.checked_add(1)?.checked_rem(4)?;
                let a = corners[i];
                let b = corners[next];
                let n = normalize(cross(sub(b, a), sub(apex, a)))?;
                planes.push((apply_pt(tf, a)?, apply_dir(tf, n)?));
            }
            Some(planes)
        }
        "IFCEXTRUDEDAREASOLID" => {
            let prof_rec = graph.get(rec.ref_arg(0)?)?;
            // Reject curved profile types so we only describe exact planar convex extrusions.
            if matches!(
                prof_rec.type_name.as_str(),
                "IFCCIRCLEPROFILEDEF" | "IFCCIRCLEHOLLOWPROFILEDEF" | "IFCELLIPSEPROFILEDEF"
            ) {
                return None;
            }
            let mut prof = decode_profile_2d(graph, prof_rec, length_to_mm, angle_to_rad).ok()?;
            if !prof.voids.is_empty() || prof.outer.len() < 3 {
                return None;
            }
            strip_closing_duplicate_2d(&mut prof.outer);
            if signed_area_2d(&prof.outer) < 0.0 {
                prof.outer.reverse();
            }
            if !is_convex_ccw_2d(&prof.outer) {
                return None;
            }
            let tf = rec
                .ref_arg(1)
                .and_then(|id| axis2_placement_any(graph, id, length_to_mm))
                .unwrap_or_else(Transform::identity);
            let dir = normalize(direction_3d(graph, rec.ref_arg(2)?)?)?;
            let depth_len = rec.number_arg(3)? * length_to_mm;
            if !valid_pos(depth_len) || dir[2].abs() <= EXTRUSION_Z_EPS {
                return None;
            }
            let sign = if dir[2] > 0.0 { 1.0 } else { -1.0 };
            let mut planes = Vec::with_capacity(prof.outer.len().checked_add(2)?);
            planes.push((
                apply_pt(tf, [0.0, 0.0, 0.0])?,
                apply_dir(tf, [0.0, 0.0, -sign])?,
            ));
            planes.push((
                apply_pt(
                    tf,
                    [dir[0] * depth_len, dir[1] * depth_len, dir[2] * depth_len],
                )?,
                apply_dir(tf, [0.0, 0.0, sign])?,
            ));
            let n_p = prof.outer.len();
            for i in 0..n_p {
                let next = i.checked_add(1)?.checked_rem(n_p)?;
                let a = [prof.outer[i][0], prof.outer[i][1], 0.0];
                let b = [prof.outer[next][0], prof.outer[next][1], 0.0];
                let n = normalize(cross(
                    sub(b, a),
                    [dir[0] * sign, dir[1] * sign, dir[2] * sign],
                ))?;
                planes.push((apply_pt(tf, a)?, apply_dir(tf, n)?));
            }
            Some(planes)
        }
        _ => None,
    }
}

fn is_convex_ccw_2d(poly: &[Vec2]) -> bool {
    let n = poly.len();
    if n < 3 {
        return false;
    }
    for i in 0..n {
        let Some(i1) = i.checked_add(1).and_then(|v| v.checked_rem(n)) else {
            return false;
        };
        let Some(i2) = i.checked_add(2).and_then(|v| v.checked_rem(n)) else {
            return false;
        };
        if cross_2d(poly[i], poly[i1], poly[i2]) < -CONVEX_TURN_EPS {
            return false;
        }
    }
    true
}

/// Subtracts a convex planar cutting solid `(cut_mesh, cut_planes)` from a host
/// mesh whose original outer convex boundary is `host_planes`.
pub(crate) fn subtract_convex_solid_from_mesh(
    host_mesh: &RawMesh,
    host_planes: &[(Vec3, Vec3)],
    cut_mesh: &RawMesh,
    cut_planes: &[(Vec3, Vec3)],
) -> Result<RawMesh, &'static str> {
    convex_solid_boolean(host_mesh, host_planes, cut_mesh, cut_planes, "DIFFERENCE")
}

/// Exact convex-vs-convex planar CSG boolean using face partitioning against
/// each solid's outward half-space planes.
pub(crate) fn convex_solid_boolean(
    mesh_a: &RawMesh,
    planes_a: &[(Vec3, Vec3)],
    mesh_b: &RawMesh,
    planes_b: &[(Vec3, Vec3)],
    op: &str,
) -> Result<RawMesh, &'static str> {
    let mut out_verts: Vec<Vec3> = Vec::new();
    let mut out_tris: Vec<[u32; 3]> = Vec::new();
    let mut vert_map: BTreeMap<[i64; 3], u32> = BTreeMap::new();

    let mut intern = |p: Vec3, verts: &mut Vec<Vec3>| -> Result<u32, &'static str> {
        let key = [
            cadmpeg_core::convert::truncate_f64_to_i64((p[0] * QUANTIZE_SCALE).round())
                .ok_or("vertex overflow")?,
            cadmpeg_core::convert::truncate_f64_to_i64((p[1] * QUANTIZE_SCALE).round())
                .ok_or("vertex overflow")?,
            cadmpeg_core::convert::truncate_f64_to_i64((p[2] * QUANTIZE_SCALE).round())
                .ok_or("vertex overflow")?,
        ];
        if let Some(&idx) = vert_map.get(&key) {
            return Ok(idx);
        }
        let idx = u32::try_from(verts.len()).map_err(|_| "vertex index overflow")?;
        verts.push(p);
        vert_map.insert(key, idx);
        Ok(idx)
    };

    let parts = partition_mesh_by_convex_planes(mesh_a, planes_b);
    let b_parts = partition_mesh_by_convex_planes(mesh_b, planes_a);

    match op {
        "INTERSECTION" => {
            emit_polys(
                &parts.inside,
                false,
                &mut intern,
                &mut out_verts,
                &mut out_tris,
            )?;
            emit_polys(
                &parts.coplanar_same,
                false,
                &mut intern,
                &mut out_verts,
                &mut out_tris,
            )?;
            emit_polys(
                &b_parts.inside,
                false,
                &mut intern,
                &mut out_verts,
                &mut out_tris,
            )?;
        }
        "UNION" => {
            emit_polys(
                &parts.outside,
                false,
                &mut intern,
                &mut out_verts,
                &mut out_tris,
            )?;
            emit_polys(
                &parts.coplanar_same,
                false,
                &mut intern,
                &mut out_verts,
                &mut out_tris,
            )?;
            emit_polys(
                &b_parts.outside,
                false,
                &mut intern,
                &mut out_verts,
                &mut out_tris,
            )?;
        }
        "DIFFERENCE" => {
            // Overlapping same-normal coplanar pieces (`coplanar_same`) are removed by B.
            emit_polys(
                &parts.outside,
                false,
                &mut intern,
                &mut out_verts,
                &mut out_tris,
            )?;
            emit_polys(
                &b_parts.inside,
                true,
                &mut intern,
                &mut out_verts,
                &mut out_tris,
            )?;
        }
        _ => return Err("unsupported convex boolean op"),
    }

    if out_tris.is_empty() {
        return Err("boolean operation produced empty solid");
    }
    let vertices = out_verts
        .into_iter()
        .map(to_finite_point)
        .collect::<Option<Vec<_>>>()
        .ok_or("non-finite vertex in boolean output")?;
    Ok(RawMesh {
        vertices,
        triangles: out_tris,
        normals: None,
    })
}

struct ConvexPartition {
    inside: Vec<Vec<Vec3>>,
    outside: Vec<Vec<Vec3>>,
    coplanar_same: Vec<Vec<Vec3>>,
}

fn partition_mesh_by_convex_planes(mesh: &RawMesh, planes: &[(Vec3, Vec3)]) -> ConvexPartition {
    let mut inside = Vec::new();
    let mut outside = Vec::new();
    let mut coplanar_same = Vec::new();
    for tri in &mesh.triangles {
        let (Ok(i0), Ok(i1), Ok(i2)) = (
            usize::try_from(tri[0]),
            usize::try_from(tri[1]),
            usize::try_from(tri[2]),
        ) else {
            continue;
        };
        let (Some(v0), Some(v1), Some(v2)) = (
            mesh.vertices.get(i0),
            mesh.vertices.get(i1),
            mesh.vertices.get(i2),
        ) else {
            continue;
        };
        let p0 = [v0.x, v0.y, v0.z];
        let p1 = [v1.x, v1.y, v1.z];
        let p2 = [v2.x, v2.y, v2.z];
        let Some(tri_n) = normalize(cross(sub(p1, p0), sub(p2, p0))) else {
            continue;
        };
        let mut remaining = vec![p0, p1, p2];
        let mut discarded = false;
        let mut is_coplanar_same = false;

        for &(plane_pt, out_n) in planes {
            if remaining.len() < 3 {
                discarded = true;
                break;
            }
            let d_all: Vec<f64> = remaining
                .iter()
                .map(|&p| dot(sub(p, plane_pt), out_n))
                .collect();
            if d_all.iter().all(|&d| d.abs() <= PLANE_EPS) {
                let align = dot(tri_n, out_n);
                if align > NORMAL_MATCH_DOT {
                    is_coplanar_same = true;
                    continue;
                }
                if align < -NORMAL_MATCH_DOT {
                    // Opposite-facing coplanar face cancels.
                    discarded = true;
                    break;
                }
            }
            let out_part = clip_poly_halfspace(&remaining, plane_pt, out_n, true);
            if out_part.len() >= 3 {
                outside.push(out_part);
            }
            remaining = clip_poly_halfspace(&remaining, plane_pt, out_n, false);
        }
        if !discarded && remaining.len() >= 3 {
            if is_coplanar_same {
                coplanar_same.push(remaining);
            } else {
                inside.push(remaining);
            }
        }
    }
    ConvexPartition {
        inside,
        outside,
        coplanar_same,
    }
}

fn clip_mesh_by_convex_planes(
    mesh: &RawMesh,
    planes: &[(Vec3, Vec3)],
    off_outline: &std::cell::Cell<usize>,
) -> Result<RawMesh, &'static str> {
    let mut cur = mesh.clone();
    for &(plane_pt, out_n) in planes {
        let keep_in = [-out_n[0], -out_n[1], -out_n[2]];
        cur = clip_mesh_by_half_space(&cur, plane_pt, keep_in, off_outline)?;
    }
    Ok(cur)
}

fn clip_poly_halfspace(poly: &[Vec3], plane_pt: Vec3, out_n: Vec3, keep_out: bool) -> Vec<Vec3> {
    let n = poly.len();
    if n < 3 {
        return Vec::new();
    }
    let sign = if keep_out { 1.0 } else { -1.0 };
    let dists: Vec<f64> = poly
        .iter()
        .map(|&p| sign * dot(sub(p, plane_pt), out_n))
        .collect();
    if dists.iter().all(|&d| d >= -PLANE_EPS) {
        return poly.to_vec();
    }
    if dists.iter().all(|&d| d <= PLANE_EPS) {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(n.checked_add(1).unwrap_or(n));
    for i in 0..n {
        let next = i.checked_add(1).and_then(|v| v.checked_rem(n)).unwrap_or(0);
        let a = poly[i];
        let b = poly[next];
        let da = dists[i];
        let db = dists[next];
        let a_in = da >= -PLANE_EPS;
        let b_in = db >= -PLANE_EPS;
        if a_in && b_in {
            out.push(b);
        } else if a_in && !b_in {
            let denom = da - db;
            if denom.abs() > 1e-18 {
                let t = (da / denom).clamp(0.0, 1.0);
                out.push(lerp3(a, b, t));
            }
        } else if !a_in && b_in {
            let denom = db - da;
            if denom.abs() > 1e-18 {
                let t = (-da / denom).clamp(0.0, 1.0);
                out.push(lerp3(a, b, t));
            }
            out.push(b);
        }
    }
    out
}

fn emit_polys(
    polys: &[Vec<Vec3>],
    flip: bool,
    intern: &mut impl FnMut(Vec3, &mut Vec<Vec3>) -> Result<u32, &'static str>,
    verts: &mut Vec<Vec3>,
    out_tris: &mut Vec<[u32; 3]>,
) -> Result<(), &'static str> {
    for poly in polys {
        if poly.len() < 3 {
            continue;
        }
        for [a, b, c] in fan_indices(poly.iter().copied()) {
            let i0 = intern(a, verts)?;
            let i1 = intern(b, verts)?;
            let i2 = intern(c, verts)?;
            if i0 != i1 && i1 != i2 && i2 != i0 {
                let p0 = verts[usize::try_from(i0).unwrap_or(0)];
                let p1 = verts[usize::try_from(i1).unwrap_or(0)];
                let p2 = verts[usize::try_from(i2).unwrap_or(0)];
                let n = cross(sub(p1, p0), sub(p2, p0));
                if dot(n, n) > 1e-18 {
                    if flip {
                        out_tris.push([i0, i2, i1]);
                    } else {
                        out_tris.push([i0, i1, i2]);
                    }
                }
            }
        }
    }
    Ok(())
}

fn aabb_overlaps(a: &RawMesh, b: &RawMesh) -> bool {
    let bounds = |m: &RawMesh| {
        let mut mn = [f64::INFINITY; 3];
        let mut mx = [f64::NEG_INFINITY; 3];
        for v in &m.vertices {
            let p = v.get();
            mn[0] = mn[0].min(p.x);
            mn[1] = mn[1].min(p.y);
            mn[2] = mn[2].min(p.z);
            mx[0] = mx[0].max(p.x);
            mx[1] = mx[1].max(p.y);
            mx[2] = mx[2].max(p.z);
        }
        (mn, mx)
    };
    let (amn, amx) = bounds(a);
    let (bmn, bmx) = bounds(b);
    amn[0] <= bmx[0] + PLANE_EPS
        && amx[0] >= bmn[0] - PLANE_EPS
        && amn[1] <= bmx[1] + PLANE_EPS
        && amx[1] >= bmn[1] - PLANE_EPS
        && amn[2] <= bmx[2] + PLANE_EPS
        && amx[2] >= bmn[2] - PLANE_EPS
}

fn concatenate_meshes(a: &RawMesh, b: &RawMesh) -> Result<RawMesh, &'static str> {
    let offset = u32::try_from(a.vertices.len()).map_err(|_| "vertex index overflow")?;
    let mut vertices = Vec::with_capacity(
        a.vertices
            .len()
            .checked_add(b.vertices.len())
            .ok_or("vertex count overflow")?,
    );
    vertices.extend_from_slice(&a.vertices);
    vertices.extend_from_slice(&b.vertices);
    let mut triangles = Vec::with_capacity(
        a.triangles
            .len()
            .checked_add(b.triangles.len())
            .ok_or("triangle count overflow")?,
    );
    triangles.extend_from_slice(&a.triangles);
    for &[i0, i1, i2] in &b.triangles {
        triangles.push([
            i0.checked_add(offset).ok_or("index overflow")?,
            i1.checked_add(offset).ok_or("index overflow")?,
            i2.checked_add(offset).ok_or("index overflow")?,
        ]);
    }
    Ok(RawMesh {
        vertices,
        triangles,
        normals: None,
    })
}

fn lerp3(a: Vec3, b: Vec3, t: f64) -> Vec3 {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}
