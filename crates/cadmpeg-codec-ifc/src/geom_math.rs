// SPDX-License-Identifier: Apache-2.0
//! Shared 2D/3D vector math, placement frames, point readers, hole-bridging,
//! and ear-clipping triangulation primitives for IFC geometry decoding.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::tessellation::fan_indices;
use cadmpeg_ir::transform::Transform;
use std::f64::consts::TAU;

use crate::parse::{EntityGraph, EntityRecord, IfcValue};

pub(crate) const CIRCLE_SEGMENTS: u32 = 32;

// resource-cap: MAX_MESH_VERTICES = 4
pub(crate) const MAX_MESH_VERTICES: usize = 2_000_000;

// resource-cap: MAX_MESH_TRIANGLES = 4
pub(crate) const MAX_MESH_TRIANGLES: usize = 4_000_000;

const FULL_REVOLVE_TOL_RAD: f64 = 1e-6;
const MIN_UNIT_VECTOR_LEN: f64 = 1e-12;
const MIN_NORMAL_LEN: f64 = 1e-15;
const MIN_EAR_CROSS_2D: f64 = 1e-12;
const BARYCENTRIC_EDGE_TOLERANCE: f64 = 1e-12;
const COINCIDENT_POINT_SQ_2D: f64 = 1e-18;

pub(crate) type Vec3 = [f64; 3];
pub(crate) type Vec2 = [f64; 2];

/// Decoded triangle mesh payload before admission into `cadmpeg_ir::tessellation::Tessellation`.
#[derive(Debug, Clone)]
pub(crate) struct RawMesh {
    pub(crate) vertices: Vec<FinitePoint3>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) normals: Option<Vec<FiniteVector3>>,
}

/// Decodes `IFCAXIS2PLACEMENT3D` or `IFCAXIS2PLACEMENT2D` into a CADIR `Transform`.
pub(crate) fn axis2_placement_any(
    graph: &EntityGraph,
    id: u64,
    length_to_mm: f64,
) -> Option<Transform> {
    let rec = graph.get(id)?;
    match rec.type_name.as_str() {
        "IFCAXIS2PLACEMENT3D" => axis2_placement_3d(graph, rec, length_to_mm),
        "IFCAXIS2PLACEMENT2D" => {
            let (origin, x_dir, y_dir) = axis2_placement_2d(graph, rec, length_to_mm);
            Transform::affine([
                [x_dir[0], y_dir[0], 0.0, origin[0]],
                [x_dir[1], y_dir[1], 0.0, origin[1]],
                [0.0, 0.0, 1.0, 0.0],
            ])
        }
        _ => None,
    }
}

/// Constructs a right-handed orthonormal frame from `IFCAXIS2PLACEMENT3D`
/// per ISO 16739-1 (default `Z=(0,0,1)`, `X=(1,0,0)`).
pub(crate) fn axis2_placement_3d(
    graph: &EntityGraph,
    rec: &EntityRecord,
    length_to_mm: f64,
) -> Option<Transform> {
    let origin = rec
        .ref_arg(0)
        .and_then(|id| cartesian_point_3d(graph, id, length_to_mm))
        .unwrap_or([0.0, 0.0, 0.0]);
    let raw_z = rec
        .ref_arg(1)
        .and_then(|id| direction_3d(graph, id))
        .unwrap_or([0.0, 0.0, 1.0]);
    let z = normalize(raw_z).unwrap_or([0.0, 0.0, 1.0]);
    let raw_x = rec
        .ref_arg(2)
        .and_then(|id| direction_3d(graph, id))
        .unwrap_or_else(|| fallback_x_for_z(z));
    let (x, y) = orthonormal_xy_from_z(z, raw_x);
    Transform::affine([
        [x[0], y[0], z[0], origin[0]],
        [x[1], y[1], z[1], origin[1]],
        [x[2], y[2], z[2], origin[2]],
    ])
}

pub(crate) fn axis2_placement_2d(
    graph: &EntityGraph,
    rec: &EntityRecord,
    length_to_mm: f64,
) -> (Vec2, Vec2, Vec2) {
    let origin = rec
        .ref_arg(0)
        .and_then(|id| cartesian_point_2d(graph, id, length_to_mm))
        .unwrap_or([0.0, 0.0]);
    let raw_x = rec
        .ref_arg(1)
        .and_then(|id| direction_2d(graph, id))
        .unwrap_or([1.0, 0.0]);
    let x_len = (raw_x[0] * raw_x[0] + raw_x[1] * raw_x[1]).sqrt();
    let x = if x_len.is_finite() && x_len > MIN_UNIT_VECTOR_LEN {
        [raw_x[0] / x_len, raw_x[1] / x_len]
    } else {
        [1.0, 0.0]
    };
    let y = [-x[1], x[0]];
    (origin, x, y)
}

/// Bridges CW hole rings into a CCW outer ring using rightmost-vertex visibility.
pub(crate) fn bridge_holes_2d(
    mut outer: Vec<Vec2>,
    mut outer_ids: Vec<usize>,
    mut holes: Vec<(Vec<Vec2>, Vec<usize>)>,
) -> (Vec<Vec2>, Vec<usize>) {
    holes.sort_by(|a, b| {
        let max_a = a.0.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
        let max_b = b.0.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
        max_b.total_cmp(&max_a)
    });

    for (hole, hole_ids) in holes {
        let Some((h_max_idx, _)) = hole
            .iter()
            .enumerate()
            .max_by(|a, b| a.1[0].total_cmp(&b.1[0]))
        else {
            continue;
        };
        let m = hole[h_max_idx];
        let bridge_idx = outer
            .iter()
            .enumerate()
            .min_by(|(_, p1), (_, p2)| {
                let d1 = dist_sq_2d(m, **p1);
                let d2 = dist_sq_2d(m, **p2);
                d1.total_cmp(&d2)
            })
            .map(|(idx, _)| idx);
        let Some(b_idx) = bridge_idx else {
            continue;
        };
        let Some(insert_pos) = b_idx.checked_add(1) else {
            continue;
        };
        let mut new_outer = Vec::with_capacity(
            outer
                .len()
                .checked_add(hole.len())
                .and_then(|v| v.checked_add(2))
                .unwrap_or(outer.len()),
        );
        let mut new_ids = Vec::with_capacity(new_outer.capacity());
        new_outer.extend_from_slice(&outer[..insert_pos]);
        new_ids.extend_from_slice(&outer_ids[..insert_pos]);
        for offset in 0..hole.len() {
            let Some(idx) = h_max_idx
                .checked_add(offset)
                .and_then(|s| s.checked_rem(hole.len()))
            else {
                continue;
            };
            new_outer.push(hole[idx]);
            new_ids.push(hole_ids[idx]);
        }
        new_outer.push(hole[h_max_idx]);
        new_ids.push(hole_ids[h_max_idx]);
        new_outer.push(outer[b_idx]);
        new_ids.push(outer_ids[b_idx]);
        new_outer.extend_from_slice(&outer[insert_pos..]);
        new_ids.extend_from_slice(&outer_ids[insert_pos..]);
        outer = new_outer;
        outer_ids = new_ids;
    }
    (outer, outer_ids)
}

/// Triangulates a simple CCW 2D polygon using ear-clipping with fan fallback.
pub(crate) fn ear_clip_2d(pts: &[Vec2]) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    if n == 3 {
        return vec![[0, 1, 2]];
    }
    let mut indices: Vec<usize> = (0..n).collect();
    let mut tris = Vec::new();
    if let Some(cap) = n.checked_sub(2) {
        tris.reserve(cap);
    }
    let mut guard = n.checked_mul(n).unwrap_or(n);

    while indices.len() > 3 && guard > 0 {
        let Some(next_guard) = guard.checked_sub(1) else {
            break;
        };
        guard = next_guard;
        let len = indices.len();
        let mut clipped = false;
        for pos in 0..len {
            let prev_pos = pos
                .checked_add(len)
                .and_then(|v| v.checked_sub(1))
                .and_then(|v| v.checked_rem(len))
                .unwrap_or(0);
            let prev = indices[prev_pos];
            let curr = indices[pos];
            let next_pos = pos
                .checked_add(1)
                .and_then(|v| v.checked_rem(len))
                .unwrap_or(0);
            let next = indices[next_pos];
            let a = pts[prev];
            let b = pts[curr];
            let c = pts[next];
            if cross_2d(a, b, c) <= MIN_EAR_CROSS_2D {
                continue;
            }
            let any_inside = indices.iter().any(|&other| {
                other != prev
                    && other != curr
                    && other != next
                    && point_in_triangle_2d(pts[other], a, b, c)
            });
            if !any_inside {
                tris.push([prev, curr, next]);
                indices.remove(pos);
                clipped = true;
                break;
            }
        }
        if !clipped {
            break;
        }
    }
    tris.extend(fan_indices(indices));
    tris
}

pub(crate) fn project_polygon_to_2d(pts: &[Vec3]) -> Option<(Vec<Vec2>, Vec3, Vec3, Vec3)> {
    let origin = pts.first().copied()?;
    let mut normal = [0.0, 0.0, 0.0];
    let n = pts.len();
    for i in 0..n {
        let curr = pts[i];
        let next = pts[i.checked_add(1)?.checked_rem(n)?];
        normal[0] += (curr[1] - next[1]) * (curr[2] + next[2]);
        normal[1] += (curr[2] - next[2]) * (curr[0] + next[0]);
        normal[2] += (curr[0] - next[0]) * (curr[1] + next[1]);
    }
    let z = normalize(normal)?;
    let (u, v) = orthonormal_xy_from_z(z, fallback_x_for_z(z));
    let projected = pts
        .iter()
        .map(|&p| {
            let rel = sub(p, origin);
            [dot(rel, u), dot(rel, v)]
        })
        .collect();
    Some((projected, origin, u, v))
}

pub(crate) fn read_point_list_3d(
    graph: &EntityGraph,
    id: u64,
    length_to_mm: f64,
) -> Result<Vec<Vec3>, &'static str> {
    let rec = graph
        .get(id)
        .ok_or("IFCCARTESIANPOINTLIST3D entity not found")?;
    if rec.type_name != "IFCCARTESIANPOINTLIST3D" {
        return Err("expected IFCCARTESIANPOINTLIST3D");
    }
    let coord_list = rec
        .list_arg(0)
        .ok_or("IFCCARTESIANPOINTLIST3D missing CoordList")?;
    if coord_list.len() > MAX_MESH_VERTICES {
        return Err("point list exceeds vertex cap");
    }
    let mut pts = Vec::with_capacity(coord_list.len());
    for entry in coord_list {
        let v = read_vec3_list(entry).ok_or("malformed 3D point entry")?;
        let scaled = scale(v, length_to_mm);
        if !scaled[0].is_finite() || !scaled[1].is_finite() || !scaled[2].is_finite() {
            return Err("non-finite scaled 3D point");
        }
        pts.push(scaled);
    }
    Ok(pts)
}

pub(crate) fn read_point_list_2d(
    graph: &EntityGraph,
    id: u64,
    length_to_mm: f64,
) -> Result<Vec<Vec2>, &'static str> {
    let rec = graph
        .get(id)
        .ok_or("IFCCARTESIANPOINTLIST2D entity not found")?;
    if rec.type_name != "IFCCARTESIANPOINTLIST2D" {
        return Err("expected IFCCARTESIANPOINTLIST2D");
    }
    let coord_list = rec
        .list_arg(0)
        .ok_or("IFCCARTESIANPOINTLIST2D missing CoordList")?;
    let mut pts = Vec::with_capacity(coord_list.len());
    for entry in coord_list {
        let list = entry.as_list().ok_or("malformed 2D point entry")?;
        let x = list
            .first()
            .and_then(IfcValue::as_number)
            .ok_or("missing X")?
            * length_to_mm;
        let y = list
            .get(1)
            .and_then(IfcValue::as_number)
            .ok_or("missing Y")?
            * length_to_mm;
        if !x.is_finite() || !y.is_finite() {
            return Err("non-finite scaled 2D point");
        }
        pts.push([x, y]);
    }
    Ok(pts)
}

pub(crate) fn cartesian_point_3d(graph: &EntityGraph, id: u64, length_to_mm: f64) -> Option<Vec3> {
    let rec = graph.get(id)?;
    if rec.type_name != "IFCCARTESIANPOINT" {
        return None;
    }
    let coords = rec.list_arg(0)?;
    let x = coords.first().and_then(IfcValue::as_number)? * length_to_mm;
    let y = coords.get(1).and_then(IfcValue::as_number).unwrap_or(0.0) * length_to_mm;
    let z = coords.get(2).and_then(IfcValue::as_number).unwrap_or(0.0) * length_to_mm;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

pub(crate) fn cartesian_point_2d(graph: &EntityGraph, id: u64, length_to_mm: f64) -> Option<Vec2> {
    let rec = graph.get(id)?;
    if rec.type_name != "IFCCARTESIANPOINT" {
        return None;
    }
    let coords = rec.list_arg(0)?;
    let x = coords.first().and_then(IfcValue::as_number)? * length_to_mm;
    let y = coords.get(1).and_then(IfcValue::as_number).unwrap_or(0.0) * length_to_mm;
    (x.is_finite() && y.is_finite()).then_some([x, y])
}

pub(crate) fn direction_3d(graph: &EntityGraph, id: u64) -> Option<Vec3> {
    let rec = graph.get(id)?;
    if rec.type_name != "IFCDIRECTION" {
        return None;
    }
    let ratios = rec.list_arg(0)?;
    let x = ratios.first().and_then(IfcValue::as_number)?;
    let y = ratios.get(1).and_then(IfcValue::as_number).unwrap_or(0.0);
    let z = ratios.get(2).and_then(IfcValue::as_number).unwrap_or(0.0);
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

pub(crate) fn direction_2d(graph: &EntityGraph, id: u64) -> Option<Vec2> {
    let rec = graph.get(id)?;
    if rec.type_name != "IFCDIRECTION" {
        return None;
    }
    let ratios = rec.list_arg(0)?;
    let x = ratios.first().and_then(IfcValue::as_number)?;
    let y = ratios.get(1).and_then(IfcValue::as_number).unwrap_or(0.0);
    (x.is_finite() && y.is_finite()).then_some([x, y])
}

pub(crate) fn read_vec3_list(val: &IfcValue) -> Option<Vec3> {
    let list = val.as_list()?;
    let x = list.first().and_then(IfcValue::as_number)?;
    let y = list.get(1).and_then(IfcValue::as_number)?;
    let z = list.get(2).and_then(IfcValue::as_number)?;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

pub(crate) fn one_based_usize(val: &IfcValue, len: usize) -> Result<usize, &'static str> {
    let raw = val.as_int().ok_or("expected integer index")?;
    if raw < 1 {
        return Err("1-based index must be >= 1");
    }
    let zero = usize::try_from(raw)
        .ok()
        .and_then(|v| v.checked_sub(1))
        .ok_or("index out of usize range")?;
    if zero >= len {
        return Err("1-based index out of bounds");
    }
    Ok(zero)
}

pub(crate) fn one_based_index(val: &IfcValue, len: usize) -> Result<u32, &'static str> {
    let zero = one_based_usize(val, len)?;
    u32::try_from(zero).map_err(|_| "vertex index exceeds u32")
}

pub(crate) fn to_finite_point(p: Vec3) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::new(p[0], p[1], p[2]))
}

pub(crate) fn to_finite_vector(v: Vec3) -> Option<FiniteVector3> {
    FiniteVector3::new(Vector3::new(v[0], v[1], v[2]))
}

pub(crate) fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(crate) fn scale(v: Vec3, s: f64) -> Vec3 {
    [v[0] * s, v[1] * s, v[2] * s]
}

pub(crate) fn normalize(v: Vec3) -> Option<Vec3> {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if !len.is_finite() || len <= MIN_NORMAL_LEN {
        return None;
    }
    let inv = 1.0 / len;
    Some([v[0] * inv, v[1] * inv, v[2] * inv])
}

pub(crate) fn fallback_x_for_z(z: Vec3) -> Vec3 {
    let Some(unit) =
        cadmpeg_ir::scalar::UnitVector3::normalized(cadmpeg_ir::math::Vector3::from(z))
    else {
        return [1.0, 0.0, 0.0];
    };
    let x = *cadmpeg_ir::scalar::reference::ReferenceRule::IFC_PLANE
        .direction(unit)
        .as_raw();
    [x.x, x.y, x.z]
}

pub(crate) fn orthonormal_xy_from_z(z: Vec3, hint_x: Vec3) -> (Vec3, Vec3) {
    let proj = dot(hint_x, z);
    let ortho_x = [
        hint_x[0] - proj * z[0],
        hint_x[1] - proj * z[1],
        hint_x[2] - proj * z[2],
    ];
    let x = normalize(ortho_x).unwrap_or_else(|| fallback_x_for_z(z));
    let y = normalize(cross(z, x)).unwrap_or([0.0, 1.0, 0.0]);
    (x, y)
}

pub(crate) fn signed_area_2d(pts: &[Vec2]) -> f64 {
    let n = pts.len();
    let mut sum = 0.0;
    for i in 0..n {
        let Some(next_i) = i.checked_add(1) else {
            return 0.0;
        };
        let a = pts[i];
        let Some(next_idx) = next_i.checked_rem(n) else {
            return 0.0;
        };
        let b = pts[next_idx];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    0.5 * sum
}

pub(crate) fn cross_2d(a: Vec2, b: Vec2, c: Vec2) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn point_in_triangle_2d(p: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    let c1 = cross_2d(a, b, p);
    let c2 = cross_2d(b, c, p);
    let c3 = cross_2d(c, a, p);
    c1 >= -BARYCENTRIC_EDGE_TOLERANCE
        && c2 >= -BARYCENTRIC_EDGE_TOLERANCE
        && c3 >= -BARYCENTRIC_EDGE_TOLERANCE
}

fn dist_sq_2d(a: Vec2, b: Vec2) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    dx * dx + dy * dy
}

pub(crate) fn points_close_2d(a: Vec2, b: Vec2) -> bool {
    dist_sq_2d(a, b) <= COINCIDENT_POINT_SQ_2D
}

pub(crate) fn strip_closing_duplicate_2d(pts: &mut Vec<Vec2>) {
    while pts.len() > 3 {
        if let (Some(&first), Some(&last)) = (pts.first(), pts.last()) {
            if points_close_2d(first, last) {
                pts.pop();
                continue;
            }
        }
        break;
    }
}

/// The turn of a revolve through the stored angle: whether it closes, the angle
/// in radians, and the count of its segments. An angle of one turn or more
/// closes, so it is one turn.
pub(crate) fn revolve_turn(signed_angle: f64) -> (bool, f64, usize) {
    let is_full = signed_angle.abs() >= TAU - FULL_REVOLVE_TOL_RAD;
    let total_angle = if is_full {
        TAU.copysign(signed_angle)
    } else {
        signed_angle
    };
    let max_steps = usize::try_from(CIRCLE_SEGMENTS).unwrap_or(32);
    let steps = cadmpeg_core::convert::truncate_f64_to_usize(
        (total_angle.abs() / TAU * f64::from(CIRCLE_SEGMENTS)).ceil(),
    )
    .unwrap_or(max_steps)
    .clamp(3, max_steps);
    (is_full, total_angle, steps)
}
