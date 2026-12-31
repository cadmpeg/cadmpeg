// SPDX-License-Identifier: Apache-2.0
//! `IFCRELVOIDSELEMENT` geometric opening subtraction (`IFCOPENINGELEMENT`)
//! in the host element's local coordinate frame.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use crate::csg::{convex_half_spaces_for_operand, subtract_convex_solid_from_mesh};
use crate::csg_brep::{apply_dir, apply_pt};
use crate::curves::decode_profile_2d;
use crate::exact_extrude::{
    emit_planar_extrude_brep, is_pure_planar_polygonal_profile, validate_and_normalize_profile,
    PlanarExtrudeSpec,
};
use crate::geom_math::{axis2_placement_any, direction_3d, normalize, scale, RawMesh, Vec2, Vec3};
use crate::geometry::{affine_inverse, decode_extruded_area_solid, relative_transform};
use crate::loss::IfcLossCode;
use crate::parse::{EntityGraph, EntityRecord, IfcValue};

const AXIS_ALIGN_EPS: f64 = 1e-6;
const AXIS_ALIGN_DOT: f64 = 1.0 - AXIS_ALIGN_EPS;
const SPAN_EPS: f64 = 1e-6;

/// Result of attempting to subtract `IFCOPENINGELEMENT` voids from a host solid.
pub(crate) enum OpeningResult {
    /// No voids subtracted (host should decode via normal pipeline).
    Unchanged,
    /// All through-openings punched cleanly into an exact analytic B-rep solid.
    ExactBrep {
        rep_id: u64,
        item_id: u64,
        body_id: BodyId,
    },
    /// Openings subtracted via exact planar convex CSG boolean into a mesh.
    BooleanMesh {
        rep_id: u64,
        item_id: u64,
        mesh: RawMesh,
    },
}

/// Parameters for subtracting `IFCOPENINGELEMENT` voids from a host solid.
pub(crate) struct OpeningSubtractInput<'a> {
    pub(crate) graph: &'a EntityGraph,
    pub(crate) host_rec: &'a EntityRecord,
    pub(crate) host_world: Option<Transform>,
    pub(crate) opening_ids: &'a BTreeSet<u64>,
    pub(crate) length_to_mm: f64,
    pub(crate) angle_to_rad: f64,
    pub(crate) host_name: Option<&'a str>,
}

/// Attempts to subtract all `opening_ids` referenced by `IFCRELVOIDSELEMENT` from
/// `host_rec`'s 3D shape in `host_rec`'s local frame.
pub(crate) fn try_subtract_host_openings(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    input: &OpeningSubtractInput<'_>,
    opening_worlds: impl Fn(u64) -> Option<Transform>,
    losses: &mut Vec<LossNote>,
) -> Result<OpeningResult, CodecError> {
    let OpeningSubtractInput {
        graph,
        host_rec,
        host_world,
        opening_ids,
        length_to_mm,
        angle_to_rad,
        host_name: _,
    } = *input;
    if opening_ids.is_empty() {
        return Ok(OpeningResult::Unchanged);
    }
    let Some((host_rep_id, host_item_rec)) = find_single_3d_shape_item(graph, host_rec) else {
        return Ok(OpeningResult::Unchanged);
    };

    // Collect valid opening 3D shape items and their transforms relative to host.
    let mut openings: Vec<(u64, &EntityRecord, Transform)> = Vec::new();
    for &oid in opening_ids {
        let Some(orec) = graph.get(oid) else {
            continue;
        };
        let Some((_orep_id, oitem)) = find_single_3d_shape_item(graph, orec) else {
            continue;
        };
        let rel =
            relative_transform(host_world, opening_worlds(oid)).unwrap_or_else(Transform::identity);
        openings.push((oid, oitem, rel));
    }
    if openings.is_empty() {
        return Ok(OpeningResult::Unchanged);
    }

    // Fast path 1: Exact planar through-opening void-loop punching -> exact BodyKind::Solid B-rep.
    if let Some(body_id) = try_punch_exact_through_openings(ctx, ir, input, &openings)? {
        return Ok(OpeningResult::ExactBrep {
            rep_id: host_rep_id,
            item_id: host_item_rec.id,
            body_id,
        });
    }

    // Path 2: Exact planar convex solid CSG subtraction (handles doors touching edges,
    // recesses, angled boxes, and multiple disjoint convex openings).
    let Some(host_planes) =
        convex_half_spaces_for_operand(graph, host_item_rec, length_to_mm, angle_to_rad, 0)
    else {
        emit_opening_loss(losses, host_rec.id, opening_ids);
        return Ok(OpeningResult::Unchanged);
    };
    let Ok(mut current_mesh) =
        eval_planar_item_mesh(graph, host_item_rec, length_to_mm, angle_to_rad)
    else {
        emit_opening_loss(losses, host_rec.id, opening_ids);
        return Ok(OpeningResult::Unchanged);
    };

    let mut subtracted_any = false;
    for (oid, oitem, rel_tf) in &openings {
        let Some(local_cut_planes) =
            convex_half_spaces_for_operand(graph, oitem, length_to_mm, angle_to_rad, 0)
        else {
            losses.push(IfcLossCode::GeometryUnsupported.note(format!(
                "IFCRELVOIDSELEMENT opening #{oid} on host #{} uses non-planar/non-convex geometry; opening not subtracted",
                host_rec.id
            )));
            continue;
        };
        let Ok(local_cut_mesh) = eval_planar_item_mesh(graph, oitem, length_to_mm, angle_to_rad)
        else {
            losses.push(IfcLossCode::GeometryUnsupported.note(format!(
                "IFCRELVOIDSELEMENT opening #{oid} on host #{} could not be evaluated; opening not subtracted",
                host_rec.id
            )));
            continue;
        };
        let Some(cut_mesh) = transform_mesh(&local_cut_mesh, *rel_tf) else {
            continue;
        };
        let Some(cut_planes) = transform_planes(&local_cut_planes, *rel_tf) else {
            continue;
        };
        match subtract_convex_solid_from_mesh(&current_mesh, &host_planes, &cut_mesh, &cut_planes) {
            Ok(next_mesh) => {
                current_mesh = next_mesh;
                subtracted_any = true;
            }
            Err(msg) => {
                losses.push(IfcLossCode::GeometryUnsupported.note(format!(
                    "IFCRELVOIDSELEMENT opening #{oid} on host #{} subtraction skipped: {msg}",
                    host_rec.id
                )));
            }
        }
    }

    if subtracted_any {
        Ok(OpeningResult::BooleanMesh {
            rep_id: host_rep_id,
            item_id: host_item_rec.id,
            mesh: current_mesh,
        })
    } else {
        Ok(OpeningResult::Unchanged)
    }
}

fn try_punch_exact_through_openings(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    input: &OpeningSubtractInput<'_>,
    openings: &[(u64, &EntityRecord, Transform)],
) -> Result<Option<BodyId>, CodecError> {
    let OpeningSubtractInput {
        graph,
        host_rec,
        length_to_mm,
        angle_to_rad,
        host_name,
        ..
    } = *input;
    let Some((_host_rep_id, host_item)) = find_single_3d_shape_item(graph, host_rec) else {
        return Ok(None);
    };
    if host_item.type_name != "IFCEXTRUDEDAREASOLID" {
        return Ok(None);
    }
    let Some(host_prof_rec) = host_item.ref_arg(0).and_then(|id| graph.get(id)) else {
        return Ok(None);
    };
    if !is_pure_planar_polygonal_profile(graph, host_prof_rec, length_to_mm) {
        return Ok(None);
    }
    let Ok(mut host_prof) = decode_profile_2d(graph, host_prof_rec, length_to_mm, angle_to_rad)
    else {
        return Ok(None);
    };
    let host_tf = host_item
        .ref_arg(1)
        .and_then(|id| axis2_placement_any(graph, id, length_to_mm))
        .unwrap_or_else(Transform::identity);
    let Some(host_dir) = host_item
        .ref_arg(2)
        .and_then(|id| direction_3d(graph, id))
        .and_then(normalize)
    else {
        return Ok(None);
    };
    let Some(host_depth) = host_item.number_arg(3).map(|d| d * length_to_mm) else {
        return Ok(None);
    };
    if !host_depth.is_finite() || host_depth <= 0.0 || host_dir[2].abs() <= SPAN_EPS {
        return Ok(None);
    }
    let Some(host_inv) = affine_inverse(host_tf) else {
        return Ok(None);
    };
    // Host extrusion spans along host_dir from 0..host_depth; in host Z it spans z_lo..z_hi.
    let (h_z0, h_z1) = if host_dir[2] >= 0.0 {
        (0.0, host_dir[2] * host_depth)
    } else {
        (host_dir[2] * host_depth, 0.0)
    };
    // Only punch exact void loops cleanly when host extrusion is perpendicular to its profile plane.
    if host_dir[0].abs() > SPAN_EPS || host_dir[1].abs() > SPAN_EPS {
        return Ok(None);
    }

    let mut new_voids: Vec<Vec<Vec2>> = Vec::new();
    for &(_oid, oitem, rel_tf) in openings {
        if oitem.type_name != "IFCEXTRUDEDAREASOLID" {
            return Ok(None);
        }
        let Some(oprof_rec) = oitem.ref_arg(0).and_then(|id| graph.get(id)) else {
            return Ok(None);
        };
        if !is_pure_planar_polygonal_profile(graph, oprof_rec, length_to_mm) {
            return Ok(None);
        }
        let Ok(oprof) = decode_profile_2d(graph, oprof_rec, length_to_mm, angle_to_rad) else {
            return Ok(None);
        };
        if !oprof.voids.is_empty() {
            return Ok(None);
        }
        let o_tf = oitem
            .ref_arg(1)
            .and_then(|id| axis2_placement_any(graph, id, length_to_mm))
            .unwrap_or_else(Transform::identity);
        let Some(o_dir) = oitem
            .ref_arg(2)
            .and_then(|id| direction_3d(graph, id))
            .and_then(normalize)
        else {
            return Ok(None);
        };
        let Some(o_depth) = oitem.number_arg(3).map(|d| d * length_to_mm) else {
            return Ok(None);
        };
        if !o_depth.is_finite() || o_depth <= 0.0 {
            return Ok(None);
        }
        let Ok(o_in_host_prof) = host_inv.compose(rel_tf).and_then(|m| m.compose(o_tf)) else {
            return Ok(None);
        };
        let Some(o_dir_in_host) = apply_dir(o_in_host_prof, o_dir) else {
            return Ok(None);
        };
        // Opening extrusion axis must align with host Z axis (parallel or anti-parallel).
        if o_dir_in_host[2].abs() < AXIS_ALIGN_DOT {
            return Ok(None);
        }
        let mut proj_ring: Vec<Vec2> = Vec::with_capacity(oprof.outer.len());
        let mut z_min = f64::INFINITY;
        let mut z_max = f64::NEG_INFINITY;
        let o_off = scale(o_dir, o_depth);
        for &[px, py] in &oprof.outer {
            let Some(p0) = apply_pt(o_in_host_prof, [px, py, 0.0]) else {
                return Ok(None);
            };
            let Some(p1) = apply_pt(o_in_host_prof, [px + o_off[0], py + o_off[1], o_off[2]])
            else {
                return Ok(None);
            };
            // Ensure opening wall is strictly vertical in host profile XY (no oblique shift).
            if (p0[0] - p1[0]).abs() > SPAN_EPS || (p0[1] - p1[1]).abs() > SPAN_EPS {
                return Ok(None);
            }
            z_min = z_min.min(p0[2]).min(p1[2]);
            z_max = z_max.max(p0[2]).max(p1[2]);
            proj_ring.push([p0[0], p0[1]]);
        }
        // Opening must span completely through host's depth [h_z0, h_z1].
        if z_min > h_z0 + SPAN_EPS || z_max < h_z1 - SPAN_EPS {
            return Ok(None);
        }
        new_voids.push(proj_ring);
    }

    host_prof.voids.extend(new_voids);
    if !validate_and_normalize_profile(&mut host_prof) {
        return Ok(None);
    }
    // Verify no void touches another (already checked in validate_and_normalize_profile,
    // which rejects touching or overlapping rings cleanly).
    emit_planar_extrude_brep(
        ctx,
        ir,
        PlanarExtrudeSpec {
            tag_base: &format!("ext-voided-{}", host_item.id),
            name: host_name,
            position: host_tf,
            dir: host_dir,
            depth: host_depth,
            profile: host_prof,
        },
    )
}

fn find_single_3d_shape_item<'a>(
    graph: &'a EntityGraph,
    prod_rec: &EntityRecord,
) -> Option<(u64, &'a EntityRecord)> {
    let shape_id = prod_rec.ref_arg(6)?;
    let shape = graph.get(shape_id)?;
    if shape.type_name != "IFCPRODUCTDEFINITIONSHAPE" {
        return None;
    }
    let reps = shape.list_arg(2)?;
    let mut found: Option<(u64, &EntityRecord)> = None;
    for rep_val in reps {
        let rep_id = rep_val.as_ref_id()?;
        let rep = graph.get(rep_id)?;
        if rep.type_name != "IFCSHAPEREPRESENTATION" {
            continue;
        }
        let label = rep
            .arg(1)
            .and_then(IfcValue::as_string_bytes)
            .map(|b| String::from_utf8_lossy(b).trim().to_ascii_uppercase())
            .unwrap_or_default();
        if matches!(
            label.as_str(),
            "AXIS" | "FOOTPRINT" | "ANNOTATION" | "BOX" | "SURVEYPOINTS" | "CLEARANCE"
        ) {
            continue;
        }
        let items = rep.list_arg(3)?;
        for item_val in items {
            let item_id = item_val.as_ref_id()?;
            let item = graph.get(item_id)?;
            if found.is_some() {
                return None; // Multiple items: leave for normal decode.
            }
            found = Some((rep_id, item));
        }
    }
    found
}

fn eval_planar_item_mesh(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
) -> Result<RawMesh, &'static str> {
    match item.type_name.as_str() {
        "IFCEXTRUDEDAREASOLID" => {
            decode_extruded_area_solid(graph, item, length_to_mm, angle_to_rad)
        }
        "IFCCSGSOLID" => {
            let root_id = item.ref_arg(0).ok_or("missing TreeRootExpression")?;
            let root = graph.get(root_id).ok_or("TreeRootExpression not found")?;
            eval_planar_item_mesh(graph, root, length_to_mm, angle_to_rad)
        }
        t if crate::csg::is_csg_primitive(t) => {
            crate::csg::csg_primitive_to_mesh(graph, item, length_to_mm)
        }
        _ => Err("unsupported opening/host geometry for planar CSG"),
    }
}

fn transform_mesh(mesh: &RawMesh, tf: Transform) -> Option<RawMesh> {
    let vertices = mesh
        .vertices
        .iter()
        .map(|v| tf.apply_point(v.get()))
        .collect::<Option<Vec<_>>>()?;
    Some(RawMesh {
        vertices,
        triangles: mesh.triangles.clone(),
        normals: None,
    })
}

fn transform_planes(planes: &[(Vec3, Vec3)], tf: Transform) -> Option<Vec<(Vec3, Vec3)>> {
    let mut out = Vec::with_capacity(planes.len());
    for &(pt, n) in planes {
        let wp = tf.apply_point(Point3::new(pt[0], pt[1], pt[2]))?.get();
        let wn = apply_dir(tf, n)?;
        out.push(([wp.x, wp.y, wp.z], wn));
    }
    Some(out)
}

fn emit_opening_loss(losses: &mut Vec<LossNote>, host_id: u64, opening_ids: &BTreeSet<u64>) {
    let ids = opening_ids
        .iter()
        .map(|id| format!("#{id}"))
        .collect::<Vec<_>>()
        .join(", ");
    losses.push(IfcLossCode::GeometryUnsupported.note(format!(
        "IFCRELVOIDSELEMENT opening(s) [{ids}] on host #{host_id} use unsupported geometry; openings not subtracted"
    )));
}
