// SPDX-License-Identifier: Apache-2.0
//! IFC4 `IFCEXTRUDEDAREASOLIDTAPERED` and `IFCREVOLVEDAREASOLIDTAPERED`
//! watertight mesh lowering with profile topology compatibility checks.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::transform::Transform;

use crate::curves::{decode_profile_2d, prepare_profile_mesh_data, PreparedProfile};
use crate::geom_math::{
    axis2_placement_any, cartesian_point_3d, cross, direction_3d, dot, normalize, scale, sub,
    RawMesh, Vec2, Vec3, CIRCLE_SEGMENTS, MAX_MESH_TRIANGLES, MAX_MESH_VERTICES,
};
use crate::parse::{EntityGraph, EntityRecord};

const MIN_REVOLVE_ANGLE_RAD: f64 = 1e-9;
const FULL_REVOLVE_TOL_RAD: f64 = 1e-6;
const COINCIDENT_POINT_SQ_3D: f64 = 1e-18;
const PROFILE_MATCH_SQ_2D: f64 = 1e-12;

/// Outcome of decoding a tapered swept solid.
pub(crate) enum TaperedOutcome {
    Mesh(RawMesh),
    Unsupported(&'static str),
    Invalid(&'static str),
}

/// Decodes IFC4 `IFCEXTRUDEDAREASOLIDTAPERED(SweptArea, Position, ExtrudedDirection, Depth, EndSweptArea)`.
pub(crate) fn decode_extruded_area_solid_tapered(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
) -> TaperedOutcome {
    let Some(start_id) = item.ref_arg(0) else {
        return TaperedOutcome::Invalid("missing SweptArea reference");
    };
    let Some(start_rec) = graph.get(start_id) else {
        return TaperedOutcome::Invalid("SweptArea entity not found");
    };
    let Some(end_id) = item.ref_arg(4) else {
        return TaperedOutcome::Invalid("missing EndSweptArea reference");
    };
    let Some(end_rec) = graph.get(end_id) else {
        return TaperedOutcome::Invalid("EndSweptArea entity not found");
    };

    let start_prof = match decode_profile_2d(graph, start_rec, length_to_mm, angle_to_rad) {
        Ok(p) => p,
        Err(e) => return TaperedOutcome::Invalid(e),
    };
    let end_prof = match decode_profile_2d(graph, end_rec, length_to_mm, angle_to_rad) {
        Ok(p) => p,
        Err(e) => return TaperedOutcome::Invalid(e),
    };
    let start_prep = match prepare_profile_mesh_data(start_prof, &graph.off_outline) {
        Ok(p) => p,
        Err(e) => return TaperedOutcome::Invalid(e),
    };
    let mut end_prep = match prepare_profile_mesh_data(end_prof, &graph.off_outline) {
        Ok(p) => p,
        Err(e) => return TaperedOutcome::Invalid(e),
    };
    if !profiles_compatible(&start_prep, &end_prep) {
        return TaperedOutcome::Unsupported(
            "incompatible start and end profile topology in IFCEXTRUDEDAREASOLIDTAPERED",
        );
    }
    align_end_profile_rotation(&start_prep, &mut end_prep);

    let position = item
        .ref_arg(1)
        .and_then(|id| axis2_placement_any(graph, id, length_to_mm))
        .unwrap_or_else(Transform::identity);
    let Some(raw_dir) = item.ref_arg(2).and_then(|id| direction_3d(graph, id)) else {
        return TaperedOutcome::Invalid("missing ExtrudedDirection");
    };
    let Some(dir) = normalize(raw_dir) else {
        return TaperedOutcome::Invalid("degenerate ExtrudedDirection");
    };
    let Some(raw_depth) = item.number_arg(3) else {
        return TaperedOutcome::Invalid("missing Depth");
    };
    let depth = raw_depth * length_to_mm;
    if !depth.is_finite() || depth <= 0.0 {
        return TaperedOutcome::Invalid("extrusion Depth must be finite and positive");
    }

    let n = start_prep.all_pts.len();
    let Some(total_verts) = n.checked_mul(2) else {
        return TaperedOutcome::Invalid("vertex count overflow");
    };
    if total_verts > MAX_MESH_VERTICES {
        return TaperedOutcome::Invalid("vertex count exceeds cap");
    }

    let mut vertices = Vec::with_capacity(total_verts);
    let offset = scale(dir, depth);
    for &[x, y] in &start_prep.all_pts {
        let Some(wp) = position.apply_point(Point3::new(x, y, 0.0)) else {
            return TaperedOutcome::Invalid("non-finite bottom vertex");
        };
        vertices.push(wp);
    }
    for &[x, y] in &end_prep.all_pts {
        let Some(wp) = position.apply_point(Point3::new(x + offset[0], y + offset[1], offset[2]))
        else {
            return TaperedOutcome::Invalid("non-finite top vertex");
        };
        vertices.push(wp);
    }

    let flip = dir[2] < 0.0;
    let mut triangles = Vec::new();
    // Bottom cap (from start profile triangulation).
    for &[a, b, c] in &start_prep.cap_tris {
        let (Ok(a0), Ok(b0), Ok(c0)) = (u32::try_from(a), u32::try_from(b), u32::try_from(c))
        else {
            return TaperedOutcome::Invalid("vertex index overflow");
        };
        if flip {
            triangles.push([a0, b0, c0]);
        } else {
            triangles.push([a0, c0, b0]);
        }
    }
    // Top cap (from end profile triangulation).
    for &[a, b, c] in &end_prep.cap_tris {
        let (Some(ai), Some(bi), Some(ci)) = (a.checked_add(n), b.checked_add(n), c.checked_add(n))
        else {
            return TaperedOutcome::Invalid("vertex index overflow");
        };
        let (Ok(a1), Ok(b1), Ok(c1)) = (u32::try_from(ai), u32::try_from(bi), u32::try_from(ci))
        else {
            return TaperedOutcome::Invalid("vertex index overflow");
        };
        if flip {
            triangles.push([a1, c1, b1]);
        } else {
            triangles.push([a1, b1, c1]);
        }
    }

    // Side walls connecting each corresponding outer/void ring vertex.
    let mut cursor = 0usize;
    let mut ring_lens = vec![start_prep.outer.len()];
    for v in &start_prep.voids {
        ring_lens.push(v.len());
    }
    for ring_len in ring_lens {
        for i in 0..ring_len {
            let Some(next) = i.checked_add(1).and_then(|v| v.checked_rem(ring_len)) else {
                return TaperedOutcome::Invalid("vertex index overflow");
            };
            let (Some(idx0), Some(idx1)) = (cursor.checked_add(i), cursor.checked_add(next)) else {
                return TaperedOutcome::Invalid("vertex index overflow");
            };
            let (Some(tidx0), Some(tidx1)) = (idx0.checked_add(n), idx1.checked_add(n)) else {
                return TaperedOutcome::Invalid("vertex index overflow");
            };
            let (Ok(b0), Ok(b1), Ok(t0), Ok(t1)) = (
                u32::try_from(idx0),
                u32::try_from(idx1),
                u32::try_from(tidx0),
                u32::try_from(tidx1),
            ) else {
                return TaperedOutcome::Invalid("vertex index overflow");
            };
            if flip {
                triangles.push([b0, t1, b1]);
                triangles.push([b0, t0, t1]);
            } else {
                triangles.push([b0, b1, t1]);
                triangles.push([b0, t1, t0]);
            }
        }
        let Some(next_cursor) = cursor.checked_add(ring_len) else {
            return TaperedOutcome::Invalid("vertex index overflow");
        };
        cursor = next_cursor;
    }

    if triangles.len() > MAX_MESH_TRIANGLES {
        return TaperedOutcome::Invalid("triangle count exceeds cap");
    }
    TaperedOutcome::Mesh(RawMesh {
        vertices,
        triangles,
        normals: None,
    })
}

/// Decodes IFC4 `IFCREVOLVEDAREASOLIDTAPERED(SweptArea, Position, Axis, Angle, EndSweptArea)`.
pub(crate) fn decode_revolved_area_solid_tapered(
    graph: &EntityGraph,
    item: &EntityRecord,
    length_to_mm: f64,
    angle_to_rad: f64,
) -> TaperedOutcome {
    let Some(start_id) = item.ref_arg(0) else {
        return TaperedOutcome::Invalid("missing SweptArea reference");
    };
    let Some(start_rec) = graph.get(start_id) else {
        return TaperedOutcome::Invalid("SweptArea entity not found");
    };
    let Some(end_id) = item.ref_arg(4) else {
        return TaperedOutcome::Invalid("missing EndSweptArea reference");
    };
    let Some(end_rec) = graph.get(end_id) else {
        return TaperedOutcome::Invalid("EndSweptArea entity not found");
    };

    let start_prof = match decode_profile_2d(graph, start_rec, length_to_mm, angle_to_rad) {
        Ok(p) => p,
        Err(e) => return TaperedOutcome::Invalid(e),
    };
    let end_prof = match decode_profile_2d(graph, end_rec, length_to_mm, angle_to_rad) {
        Ok(p) => p,
        Err(e) => return TaperedOutcome::Invalid(e),
    };
    let start_prep = match prepare_profile_mesh_data(start_prof, &graph.off_outline) {
        Ok(p) => p,
        Err(e) => return TaperedOutcome::Invalid(e),
    };
    let mut end_prep = match prepare_profile_mesh_data(end_prof, &graph.off_outline) {
        Ok(p) => p,
        Err(e) => return TaperedOutcome::Invalid(e),
    };
    if !profiles_compatible(&start_prep, &end_prep) {
        return TaperedOutcome::Unsupported(
            "incompatible start and end profile topology in IFCREVOLVEDAREASOLIDTAPERED",
        );
    }
    align_end_profile_rotation(&start_prep, &mut end_prep);

    let position = item
        .ref_arg(1)
        .and_then(|id| axis2_placement_any(graph, id, length_to_mm))
        .unwrap_or_else(Transform::identity);
    let Some(axis_id) = item.ref_arg(2) else {
        return TaperedOutcome::Invalid("missing Axis reference");
    };
    let Some(axis_rec) = graph.get(axis_id) else {
        return TaperedOutcome::Invalid("Axis entity not found");
    };
    if axis_rec.type_name != "IFCAXIS1PLACEMENT" {
        return TaperedOutcome::Invalid("expected IFCAXIS1PLACEMENT for Axis");
    }
    let axis_origin = axis_rec
        .ref_arg(0)
        .and_then(|id| cartesian_point_3d(graph, id, length_to_mm))
        .unwrap_or([0.0, 0.0, 0.0]);
    let raw_axis_dir = axis_rec
        .ref_arg(1)
        .and_then(|id| direction_3d(graph, id))
        .unwrap_or([0.0, 0.0, 1.0]);
    let Some(axis_dir) = normalize(raw_axis_dir) else {
        return TaperedOutcome::Invalid("degenerate revolution Axis direction");
    };

    let Some(raw_angle) = item.number_arg(3) else {
        return TaperedOutcome::Invalid("missing revolution Angle");
    };
    let signed_angle = raw_angle * angle_to_rad;
    if !signed_angle.is_finite() || signed_angle.abs() < MIN_REVOLVE_ANGLE_RAD {
        return TaperedOutcome::Invalid("revolution Angle must be finite and non-zero");
    }

    let profiles_equal = start_prep
        .all_pts
        .iter()
        .zip(end_prep.all_pts.iter())
        .all(|(a, b)| {
            let dx = a[0] - b[0];
            let dy = a[1] - b[1];
            dx * dx + dy * dy <= PROFILE_MATCH_SQ_2D
        });
    let is_full_closed = signed_angle.abs() >= TAU - FULL_REVOLVE_TOL_RAD && profiles_equal;
    let total_angle = if signed_angle.abs() >= TAU - FULL_REVOLVE_TOL_RAD {
        if signed_angle >= 0.0 {
            TAU
        } else {
            -TAU
        }
    } else {
        signed_angle
    };
    let steps_f = (total_angle.abs() / TAU * f64::from(CIRCLE_SEGMENTS)).ceil();
    let max_steps = usize::try_from(CIRCLE_SEGMENTS).unwrap_or(32);
    let steps = cadmpeg_core::convert::truncate_f64_to_usize(steps_f)
        .unwrap_or(max_steps)
        .clamp(3, max_steps);
    let Some(ring_count) = (if is_full_closed {
        Some(steps)
    } else {
        steps.checked_add(1)
    }) else {
        return TaperedOutcome::Invalid("ring count overflow");
    };

    let n = start_prep.all_pts.len();
    let Some(total_verts) = n.checked_mul(ring_count) else {
        return TaperedOutcome::Invalid("vertex count overflow");
    };
    if total_verts > MAX_MESH_VERTICES {
        return TaperedOutcome::Invalid("vertex count exceeds cap");
    }

    let mut local_pts: Vec<Vec3> = Vec::with_capacity(total_verts);
    let mut vertices: Vec<FinitePoint3> = Vec::with_capacity(total_verts);
    let steps_f64 =
        cadmpeg_core::convert::f64_from_i64(i64::try_from(steps).unwrap_or(1)).unwrap_or(1.0);
    for s in 0..ring_count {
        let frac = cadmpeg_core::convert::f64_from_i64(i64::try_from(s).unwrap_or(0))
            .unwrap_or(0.0)
            / steps_f64;
        let theta = total_angle * frac;
        let (sin_t, cos_t) = theta.sin_cos();
        for (pa, pb) in start_prep.all_pts.iter().zip(end_prep.all_pts.iter()) {
            let lx = pa[0] + (pb[0] - pa[0]) * frac;
            let ly = pa[1] + (pb[1] - pa[1]) * frac;
            let p = [lx, ly, 0.0];
            let r = sub(p, axis_origin);
            let k_dot_r = dot(axis_dir, r);
            let k_cross_r = cross(axis_dir, r);
            let rot = [
                axis_origin[0]
                    + r[0] * cos_t
                    + k_cross_r[0] * sin_t
                    + axis_dir[0] * k_dot_r * (1.0 - cos_t),
                axis_origin[1]
                    + r[1] * cos_t
                    + k_cross_r[1] * sin_t
                    + axis_dir[1] * k_dot_r * (1.0 - cos_t),
                axis_origin[2]
                    + r[2] * cos_t
                    + k_cross_r[2] * sin_t
                    + axis_dir[2] * k_dot_r * (1.0 - cos_t),
            ];
            let Some(wp) = position.apply_point(Point3::new(rot[0], rot[1], rot[2])) else {
                return TaperedOutcome::Invalid("non-finite revolved vertex");
            };
            local_pts.push(rot);
            vertices.push(wp);
        }
    }

    let mut cx = 0.0;
    let mut cy = 0.0;
    for &[x, y] in &start_prep.outer {
        cx += x;
        cy += y;
    }
    let inv_len = 1.0
        / cadmpeg_core::convert::f64_from_i64(i64::try_from(start_prep.outer.len()).unwrap_or(1))
            .unwrap_or(1.0);
    let centroid = [cx * inv_len, cy * inv_len, 0.0];
    let vel = cross(axis_dir, sub(centroid, axis_origin));
    let flip = (vel[2] * total_angle) < 0.0;

    let mut triangles = Vec::new();
    let mut ring_lens = vec![start_prep.outer.len()];
    for v in &start_prep.voids {
        ring_lens.push(v.len());
    }
    let mut cursor = 0usize;
    for ring_len in ring_lens {
        for s in 0..steps {
            let Some(next_s) = s.checked_add(1).and_then(|v| v.checked_rem(ring_count)) else {
                return TaperedOutcome::Invalid("ring index overflow");
            };
            let (Some(base0), Some(base1)) = (s.checked_mul(n), next_s.checked_mul(n)) else {
                return TaperedOutcome::Invalid("vertex index overflow");
            };
            for i in 0..ring_len {
                let Some(next_i) = i.checked_add(1).and_then(|v| v.checked_rem(ring_len)) else {
                    return TaperedOutcome::Invalid("vertex index overflow");
                };
                let (Some(idx0), Some(idx1)) = (cursor.checked_add(i), cursor.checked_add(next_i))
                else {
                    return TaperedOutcome::Invalid("vertex index overflow");
                };
                let (Some(b0u), Some(b1u), Some(t0u), Some(t1u)) = (
                    base0.checked_add(idx0),
                    base0.checked_add(idx1),
                    base1.checked_add(idx0),
                    base1.checked_add(idx1),
                ) else {
                    return TaperedOutcome::Invalid("vertex index overflow");
                };
                let deg0 = points_close_3d(local_pts[b0u], local_pts[t0u]);
                let deg1 = points_close_3d(local_pts[b1u], local_pts[t1u]);
                if deg0 && deg1 {
                    continue;
                }
                let (Ok(b0), Ok(b1), Ok(t0), Ok(t1)) = (
                    u32::try_from(b0u),
                    u32::try_from(b1u),
                    u32::try_from(t0u),
                    u32::try_from(t1u),
                ) else {
                    return TaperedOutcome::Invalid("vertex index overflow");
                };
                if deg0 {
                    triangles.push(if flip { [b0, t1, b1] } else { [b0, b1, t1] });
                } else if deg1 {
                    triangles.push(if flip { [b0, t0, t1] } else { [b0, t1, t0] });
                } else if flip {
                    triangles.push([b0, t1, b1]);
                    triangles.push([b0, t0, t1]);
                } else {
                    triangles.push([b0, b1, t1]);
                    triangles.push([b0, t1, t0]);
                }
            }
        }
        let Some(next_cursor) = cursor.checked_add(ring_len) else {
            return TaperedOutcome::Invalid("vertex index overflow");
        };
        cursor = next_cursor;
    }

    if !is_full_closed {
        let Some(end_base) = steps.checked_mul(n) else {
            return TaperedOutcome::Invalid("vertex index overflow");
        };
        for &[a, b, c] in &start_prep.cap_tris {
            let (Ok(a0), Ok(b0), Ok(c0)) = (u32::try_from(a), u32::try_from(b), u32::try_from(c))
            else {
                return TaperedOutcome::Invalid("vertex index overflow");
            };
            triangles.push(if flip { [a0, b0, c0] } else { [a0, c0, b0] });
        }
        for &[a, b, c] in &end_prep.cap_tris {
            let (Some(ai), Some(bi), Some(ci)) = (
                end_base.checked_add(a),
                end_base.checked_add(b),
                end_base.checked_add(c),
            ) else {
                return TaperedOutcome::Invalid("vertex index overflow");
            };
            let (Ok(a1), Ok(b1), Ok(c1)) =
                (u32::try_from(ai), u32::try_from(bi), u32::try_from(ci))
            else {
                return TaperedOutcome::Invalid("vertex index overflow");
            };
            triangles.push(if flip { [a1, c1, b1] } else { [a1, b1, c1] });
        }
    }

    if triangles.is_empty() {
        return TaperedOutcome::Invalid("tapered revolved solid produced no triangles");
    }
    if triangles.len() > MAX_MESH_TRIANGLES {
        return TaperedOutcome::Invalid("triangle count exceeds cap");
    }
    TaperedOutcome::Mesh(RawMesh {
        vertices,
        triangles,
        normals: None,
    })
}

fn profiles_compatible(a: &PreparedProfile, b: &PreparedProfile) -> bool {
    if a.outer.len() != b.outer.len() || a.voids.len() != b.voids.len() {
        return false;
    }
    a.voids
        .iter()
        .zip(b.voids.iter())
        .all(|(va, vb)| va.len() == vb.len())
}

/// Cyclically shifts the end outer ring (and remaps its cap triangles) so
/// vertex correspondence minimizes total squared distance to the start ring.
fn align_end_profile_rotation(start: &PreparedProfile, end: &mut PreparedProfile) {
    let n = end.outer.len();
    if n < 3 {
        return;
    }
    let mut best_shift = 0usize;
    let mut best_cost = f64::INFINITY;
    for shift in 0..n {
        let mut cost = 0.0;
        for (i, sp) in start.outer.iter().enumerate() {
            let Some(ei) = i.checked_add(shift).and_then(|v| v.checked_rem(n)) else {
                return;
            };
            let ep = end.outer[ei];
            let dx = sp[0] - ep[0];
            let dy = sp[1] - ep[1];
            cost += dx * dx + dy * dy;
        }
        if cost < best_cost {
            best_cost = cost;
            best_shift = shift;
        }
    }
    if best_shift == 0 {
        return;
    }
    let shifted_outer: Vec<Vec2> = (0..n)
        .filter_map(|i| {
            let ei = i.checked_add(best_shift)?.checked_rem(n)?;
            end.outer.get(ei).copied()
        })
        .collect();
    if shifted_outer.len() != n {
        return;
    }
    end.outer = shifted_outer;
    end.all_pts[..n].copy_from_slice(&end.outer);
    // Remap outer indices inside cap_tris (old index `ei` moved to `(ei + n - shift) % n`).
    let Some(back_shift) = n.checked_sub(best_shift) else {
        return;
    };
    for tri in &mut end.cap_tris {
        for idx in tri.iter_mut() {
            if *idx < n {
                if let Some(mapped) = idx.checked_add(back_shift).and_then(|v| v.checked_rem(n)) {
                    *idx = mapped;
                }
            }
        }
    }
}

fn points_close_3d(a: Vec3, b: Vec3) -> bool {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    dx * dx + dy * dy + dz * dz <= COINCIDENT_POINT_SQ_3D
}
