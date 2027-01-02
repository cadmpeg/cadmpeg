// SPDX-License-Identifier: Apache-2.0
//! Faceted, triangulated, polygonal, and surface-model mesh decoding for IFC
//! (`IFCTRIANGULATEDFACESET`, `IFCPOLYGONALFACESET`, `IFCFACETEDBREP`,
//! `IFCFACETEDBREPWITHVOIDS`, `IFCSHELLBASEDSURFACEMODEL`,
//! `IFCFACEBASEDSURFACEMODEL`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::index_from_u32;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::tessellation::UsedVertices;

use crate::geom_math::{
    cartesian_point_3d, cross, cut_ring, dot, ear_clip_holed, normalize, one_based_usize,
    project_polygon_to_2d, read_point_list_3d, read_vec3_list, signed_area_2d, sub,
    to_finite_point, to_finite_vector, RawMesh, Vec2, Vec3, MAX_MESH_TRIANGLES, MAX_MESH_VERTICES,
};
use crate::parse::{EntityGraph, EntityRecord, IfcValue};

/// Decodes `IFCTRIANGULATEDFACESET`.
pub(crate) fn decode_triangulated_face_set(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
) -> Result<(RawMesh, Option<&'static str>), &'static str> {
    let coords_id = item.ref_arg(0).ok_or("missing Coordinates reference")?;
    let raw_pts = read_point_list_3d(graph, coords_id, length_to_mm)?;
    if raw_pts.len() > MAX_MESH_VERTICES {
        return Err("vertex count exceeds cap");
    }
    let vertices = raw_pts
        .into_iter()
        .map(to_finite_point)
        .collect::<Option<Vec<_>>>()
        .ok_or("non-finite vertex coordinate")?;
    let vertex_count = vertices.len();

    let mut unread = None;
    let normals = match item.list_arg(1) {
        Some(norm_list) if !norm_list.is_empty() => {
            let mut decoded = Vec::with_capacity(norm_list.len());
            for entry in norm_list {
                let v = read_vec3_list(entry).ok_or("malformed normal entry")?;
                let n = normalize(v).unwrap_or(v);
                decoded.push(to_finite_vector(n).ok_or("non-finite normal vector")?);
            }
            if decoded.len() == vertex_count {
                Some(decoded)
            } else {
                unread = Some("Normals does not state one normal for each point");
                None
            }
        }
        _ => None,
    };

    // The first IFC4 release states NormalIndex, a list of triples, where
    // later releases state PnIndex, a list of integers.
    let pn_list = item
        .list_arg(4)
        .filter(|list| list.iter().all(|entry| entry.as_list().is_none()));
    let pn = point_index(pn_list, vertex_count)?;

    let coord_index = item.list_arg(3).ok_or("missing CoordIndex list")?;
    if coord_index.len() > MAX_MESH_TRIANGLES {
        return Err("triangle count exceeds cap");
    }
    let mut triangles = Vec::with_capacity(coord_index.len());
    for tri_val in coord_index {
        let Some(triple) = tri_val.as_list() else {
            return Err("triangle index entry is not a list");
        };
        if triple.len() != 3 {
            return Err("triangle index entry must have 3 indices");
        }
        let corner = |value| {
            let row = point_row(value, pn.as_deref(), vertex_count)?;
            u32::try_from(row).map_err(|_| "vertex index exceeds u32")
        };
        triangles.push([
            corner(&triple[0])?,
            corner(&triple[1])?,
            corner(&triple[2])?,
        ]);
    }
    if triangles.is_empty() {
        return Err("triangulated face set contains no triangles");
    }
    let mesh = over_used_points(&vertices, triangles, normals.as_deref())?;
    Ok((mesh, unread))
}

/// The row of the point list that each entry of a `PnIndex` names, or `None`
/// where the face set states none.
fn point_index(
    list: Option<&[IfcValue]>,
    points: usize,
) -> Result<Option<Vec<usize>>, &'static str> {
    list.filter(|list| !list.is_empty())
        .map(|list| {
            list.iter()
                .map(|entry| one_based_usize(entry, points))
                .collect()
        })
        .transpose()
}

/// The row of the point list that a face index names, through `pn` where stated.
fn point_row(value: &IfcValue, pn: Option<&[usize]>, points: usize) -> Result<usize, &'static str> {
    match pn {
        Some(table) => {
            let entry = one_based_usize(value, table.len())?;
            table.get(entry).copied().ok_or("PnIndex out of range")
        }
        None => one_based_usize(value, points),
    }
}

/// The mesh of a face set over the points of its list that `triangles` name, in
/// list order. `normals` states one normal for each listed point.
fn over_used_points(
    vertices: &[FinitePoint3],
    mut triangles: Vec<[u32; 3]>,
    normals: Option<&[FiniteVector3]>,
) -> Result<RawMesh, &'static str> {
    const OUTSIDE: &str = "face set index is outside its point list";
    let mut used = UsedVertices::in_table_order(
        vertices.len(),
        triangles.iter().flatten().map(|&row| index_from_u32(row)),
    )
    .ok_or(OUTSIDE)?;
    for triangle in &mut triangles {
        *triangle = used.triangle(triangle.map(index_from_u32)).ok_or(OUTSIDE)?;
    }
    let vertices = used
        .rows()
        .iter()
        .map(|&row| vertices.get(row).copied())
        .collect::<Option<Vec<_>>>()
        .ok_or(OUTSIDE)?;
    let normals = match normals {
        Some(normals) => Some(
            used.rows()
                .iter()
                .map(|&row| normals.get(row).copied())
                .collect::<Option<Vec<_>>>()
                .ok_or(OUTSIDE)?,
        ),
        None => None,
    };
    Ok(RawMesh {
        vertices,
        triangles,
        normals,
    })
}

/// Decodes `IFCPOLYGONALFACESET` (`IFCINDEXEDPOLYGONALFACE` / `IFCINDEXEDPOLYGONALFACEWITHVOIDS`).
pub(crate) fn decode_polygonal_face_set(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
) -> Result<RawMesh, &'static str> {
    let coords_id = item.ref_arg(0).ok_or("missing Coordinates reference")?;
    let raw_pts = read_point_list_3d(graph, coords_id, length_to_mm)?;
    if raw_pts.len() > MAX_MESH_VERTICES {
        return Err("vertex count exceeds cap");
    }
    let vertices = raw_pts
        .iter()
        .copied()
        .map(to_finite_point)
        .collect::<Option<Vec<_>>>()
        .ok_or("non-finite vertex coordinate")?;
    let raw_count = raw_pts.len();

    let pn = point_index(item.list_arg(3), raw_count)?;
    let map_idx = |value: &IfcValue| point_row(value, pn.as_deref(), raw_count);

    let faces = item.list_arg(2).ok_or("missing Faces list")?;
    let mut triangles = Vec::new();
    for face_ref in faces {
        let Some(face_id) = face_ref.as_ref_id() else {
            continue;
        };
        let Some(face) = graph.get(face_id) else {
            continue;
        };
        let outer_vals = match face.type_name.as_str() {
            "IFCINDEXEDPOLYGONALFACE" | "IFCINDEXEDPOLYGONALFACEWITHVOIDS" => {
                face.list_arg(0).ok_or("face missing CoordIndex")?
            }
            _ => continue,
        };
        let mut outer_indices = Vec::with_capacity(outer_vals.len());
        for v in outer_vals {
            outer_indices.push(map_idx(v)?);
        }
        if outer_indices.len() < 3 {
            continue;
        }
        let mut hole_indices = Vec::new();
        if face.type_name == "IFCINDEXEDPOLYGONALFACEWITHVOIDS" {
            if let Some(inner_lists) = face.list_arg(1) {
                for inner_val in inner_lists {
                    if let Some(inner_list) = inner_val.as_list() {
                        let mut hole = Vec::with_capacity(inner_list.len());
                        for v in inner_list {
                            hole.push(map_idx(v)?);
                        }
                        if hole.len() >= 3 {
                            hole_indices.push(hole);
                        }
                    }
                }
            }
        }
        triangulate_indexed_face(
            &raw_pts,
            &outer_indices,
            &hole_indices,
            &mut triangles,
            &graph.off_outline,
        )?;
        if triangles.len() > MAX_MESH_TRIANGLES {
            return Err("triangle count exceeds cap");
        }
    }
    if triangles.is_empty() {
        return Err("polygonal face set produced no triangles");
    }
    over_used_points(&vertices, triangles, None)
}

/// Decodes `IFCFACETEDBREP` and `IFCFACETEDBREPWITHVOIDS` (outer + inward-facing void shells).
pub(crate) fn decode_faceted_brep(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
) -> Result<RawMesh, &'static str> {
    let outer_id = item.ref_arg(0).ok_or("missing Outer shell reference")?;
    let mut raw_pts: Vec<Vec3> = Vec::new();
    let mut pt_index: BTreeMap<u64, usize> = BTreeMap::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();

    append_shell_faces(
        graph,
        outer_id,
        length_to_mm,
        false,
        &mut raw_pts,
        &mut pt_index,
        &mut triangles,
    )?;

    if item.type_name == "IFCFACETEDBREPWITHVOIDS" {
        if let Some(void_refs) = item.list_arg(1) {
            for void_ref in void_refs {
                let Some(void_id) = void_ref.as_ref_id() else {
                    continue;
                };
                let start_tri = triangles.len();
                let mut void_pt_index: BTreeMap<u64, usize> = BTreeMap::new();
                if append_shell_faces(
                    graph,
                    void_id,
                    length_to_mm,
                    false,
                    &mut raw_pts,
                    &mut void_pt_index,
                    &mut triangles,
                )
                .is_ok()
                {
                    // Ensure void cavity triangles face inward (negative signed volume).
                    let void_slice = &mut triangles[start_tri..];
                    if signed_volume_of_triangles(&raw_pts, void_slice) > 0.0 {
                        for tri in void_slice {
                            tri.swap(1, 2);
                        }
                    }
                }
            }
        }
    }

    if triangles.is_empty() {
        return Err("faceted brep produced no triangles");
    }
    let vertices = raw_pts
        .into_iter()
        .map(to_finite_point)
        .collect::<Option<Vec<_>>>()
        .ok_or("non-finite vertex coordinate")?;
    Ok(RawMesh {
        vertices,
        triangles,
        normals: None,
    })
}

/// Decodes `IFCSHELLBASEDSURFACEMODEL` and `IFCFACEBASEDSURFACEMODEL`.
pub(crate) fn decode_surface_model(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
) -> Result<RawMesh, &'static str> {
    let shell_refs = item
        .list_arg(0)
        .ok_or("missing surface model shells list")?;
    let mut raw_pts: Vec<Vec3> = Vec::new();
    let mut pt_index: BTreeMap<u64, usize> = BTreeMap::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();

    for shell_ref in shell_refs {
        let Some(shell_id) = shell_ref.as_ref_id() else {
            continue;
        };
        append_shell_faces(
            graph,
            shell_id,
            length_to_mm,
            true,
            &mut raw_pts,
            &mut pt_index,
            &mut triangles,
        )?;
    }

    if triangles.is_empty() {
        return Err("surface model produced no triangles");
    }
    let vertices = raw_pts
        .into_iter()
        .map(to_finite_point)
        .collect::<Option<Vec<_>>>()
        .ok_or("non-finite vertex coordinate")?;
    Ok(RawMesh {
        vertices,
        triangles,
        normals: None,
    })
}

fn append_shell_faces(
    graph: &EntityGraph,
    shell_id: u64,
    length_to_mm: f64,
    allow_connected_face_set: bool,
    raw_pts: &mut Vec<Vec3>,
    pt_index: &mut BTreeMap<u64, usize>,
    triangles: &mut Vec<[u32; 3]>,
) -> Result<(), &'static str> {
    let shell = graph.get(shell_id).ok_or("shell entity not found")?;
    let valid = shell.type_name == "IFCCLOSEDSHELL"
        || shell.type_name == "IFCOPENSHELL"
        || (allow_connected_face_set && shell.type_name == "IFCCONNECTEDFACESET");
    if !valid {
        return Err("expected IFCCLOSEDSHELL, IFCOPENSHELL, or IFCCONNECTEDFACESET");
    }
    let face_refs = shell.list_arg(0).ok_or("shell missing CfsFaces list")?;

    for face_ref in face_refs {
        let Some(face_id) = face_ref.as_ref_id() else {
            continue;
        };
        let Some(face) = graph.get(face_id) else {
            continue;
        };
        if face.type_name != "IFCFACE" {
            continue;
        }
        let Some(bounds) = face.list_arg(0) else {
            continue;
        };
        let mut outer_loop: Option<Vec<usize>> = None;
        let mut holes: Vec<Vec<usize>> = Vec::new();

        for bound_ref in bounds {
            let Some(bound_id) = bound_ref.as_ref_id() else {
                continue;
            };
            let Some(bound) = graph.get(bound_id) else {
                continue;
            };
            let is_outer = bound.type_name == "IFCFACEOUTERBOUND";
            if !is_outer && bound.type_name != "IFCFACEBOUND" {
                continue;
            }
            let Some(loop_id) = bound.ref_arg(0) else {
                continue;
            };
            let orientation = bound.bool_arg(1).unwrap_or(true);
            let Some(polyloop) = graph.get(loop_id) else {
                continue;
            };
            if polyloop.type_name != "IFCPOLYLOOP" {
                continue;
            }
            let Some(pt_refs) = polyloop.list_arg(0) else {
                continue;
            };
            let mut ring = Vec::with_capacity(pt_refs.len());
            for pt_ref in pt_refs {
                let Some(pt_id) = pt_ref.as_ref_id() else {
                    continue;
                };
                let idx = if let Some(&existing) = pt_index.get(&pt_id) {
                    existing
                } else {
                    let pt = cartesian_point_3d(graph, pt_id, length_to_mm)
                        .ok_or("IFCPOLYLOOP references missing or invalid point")?;
                    if raw_pts.len() >= MAX_MESH_VERTICES {
                        return Err("vertex count exceeds cap");
                    }
                    let new_idx = raw_pts.len();
                    raw_pts.push(pt);
                    pt_index.insert(pt_id, new_idx);
                    new_idx
                };
                ring.push(idx);
            }
            if !orientation {
                ring.reverse();
            }
            if ring.len() < 3 {
                continue;
            }
            if is_outer || outer_loop.is_none() {
                if let Some(prev) = outer_loop.replace(ring) {
                    holes.push(prev);
                }
            } else {
                holes.push(ring);
            }
        }

        if let Some(outer) = outer_loop {
            triangulate_indexed_face(raw_pts, &outer, &holes, triangles, &graph.off_outline)?;
            if triangles.len() > MAX_MESH_TRIANGLES {
                return Err("triangle count exceeds cap");
            }
        }
    }
    Ok(())
}

fn signed_volume_of_triangles(pts: &[Vec3], tris: &[[u32; 3]]) -> f64 {
    let mut sum = 0.0;
    for tri in tris {
        let (Ok(i0), Ok(i1), Ok(i2)) = (
            usize::try_from(tri[0]),
            usize::try_from(tri[1]),
            usize::try_from(tri[2]),
        ) else {
            continue;
        };
        let (Some(&a), Some(&b), Some(&c)) = (pts.get(i0), pts.get(i1), pts.get(i2)) else {
            continue;
        };
        sum += dot(a, cross(b, c));
    }
    sum / 6.0
}

fn triangulate_indexed_face(
    raw_pts: &[Vec3],
    outer_indices: &[usize],
    hole_indices: &[Vec<usize>],
    out_tris: &mut Vec<[u32; 3]>,
    off_outline: &std::cell::Cell<usize>,
) -> Result<(), &'static str> {
    let mut outer_pts: Vec<Vec3> = Vec::with_capacity(outer_indices.len());
    let mut outer_clean: Vec<usize> = Vec::with_capacity(outer_indices.len());
    for &idx in outer_indices {
        let Some(&pt) = raw_pts.get(idx) else {
            return Err("face vertex index out of bounds");
        };
        if outer_clean.last().is_some_and(|&prev| prev == idx) {
            continue;
        }
        outer_pts.push(pt);
        outer_clean.push(idx);
    }
    if outer_clean.len() > 2 && outer_clean.first() == outer_clean.last() {
        outer_clean.pop();
        outer_pts.pop();
    }
    if outer_clean.len() < 3 {
        return Ok(());
    }
    if outer_clean.len() == 3 && hole_indices.is_empty() {
        out_tris.push([
            u32::try_from(outer_clean[0]).map_err(|_| "vertex index overflow")?,
            u32::try_from(outer_clean[1]).map_err(|_| "vertex index overflow")?,
            u32::try_from(outer_clean[2]).map_err(|_| "vertex index overflow")?,
        ]);
        return Ok(());
    }

    let Some((outer_2d_raw, origin, u_axis, v_axis)) = project_polygon_to_2d(&outer_pts) else {
        // Fallback triangulation via shared polygon cutter when normal is degenerate.
        let ring: Vec<cadmpeg_ir::math::Point3> = outer_pts
            .iter()
            .map(|&p| cadmpeg_ir::math::Point3::new(p[0], p[1], p[2]))
            .collect();
        for [a, b, c] in cut_ring(&ring, off_outline) {
            let i0 = u32::try_from(outer_clean[a]).map_err(|_| "vertex index overflow")?;
            let i1 = u32::try_from(outer_clean[b]).map_err(|_| "vertex index overflow")?;
            let i2 = u32::try_from(outer_clean[c]).map_err(|_| "vertex index overflow")?;
            out_tris.push([i0, i1, i2]);
        }
        return Ok(());
    };

    let mut outer_2d = outer_2d_raw;
    let mut flip_winding = false;
    if signed_area_2d(&outer_2d) < 0.0 {
        outer_2d.reverse();
        outer_clean.reverse();
        flip_winding = true;
    }

    let mut holes_2d: Vec<(Vec<Vec2>, Vec<usize>)> = Vec::new();
    for hole in hole_indices {
        let mut h_idx: Vec<usize> = Vec::with_capacity(hole.len());
        let mut h_2d: Vec<Vec2> = Vec::with_capacity(hole.len());
        for &idx in hole {
            let Some(&pt) = raw_pts.get(idx) else {
                continue;
            };
            if h_idx.last().is_some_and(|&prev| prev == idx) {
                continue;
            }
            let rel = sub(pt, origin);
            h_2d.push([dot(rel, u_axis), dot(rel, v_axis)]);
            h_idx.push(idx);
        }
        if h_idx.len() > 2 && h_idx.first() == h_idx.last() {
            h_idx.pop();
            h_2d.pop();
        }
        if h_idx.len() >= 3 {
            // Holes must be CW relative to CCW outer loop.
            if signed_area_2d(&h_2d) > 0.0 {
                h_2d.reverse();
                h_idx.reverse();
            }
            holes_2d.push((h_2d, h_idx));
        }
    }

    let mut points = outer_2d;
    let mut ids = outer_clean;
    let outer_ring = (0..points.len()).collect();
    let mut hole_rings = Vec::with_capacity(holes_2d.len());
    for (hole_pts, hole_ids) in holes_2d {
        let base = points.len();
        points.extend(hole_pts);
        ids.extend(hole_ids);
        hole_rings.push((base..points.len()).collect());
    }

    let tris = ear_clip_holed(&points, outer_ring, hole_rings, off_outline);
    for [a, b, c] in tris {
        let ia = u32::try_from(ids[a]).map_err(|_| "vertex index overflow")?;
        let ib = u32::try_from(ids[b]).map_err(|_| "vertex index overflow")?;
        let ic = u32::try_from(ids[c]).map_err(|_| "vertex index overflow")?;
        if flip_winding {
            out_tris.push([ia, ic, ib]);
        } else {
            out_tris.push([ia, ib, ic]);
        }
    }
    Ok(())
}
